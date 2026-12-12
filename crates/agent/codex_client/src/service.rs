use agentelier_agent_account::{AccessCredential, ModelRequestError, ModelSendError};
use reqwest::{Client, ClientBuilder, RequestBuilder, Response, redirect::Policy};
use serde_json::Value;
use std::{error::Error, time::Duration};

const RESPONSE_IDLE_TIMEOUT: Duration = Duration::from_mins(5);

pub(crate) type SendError = ModelSendError<RequestFailure>;

pub(crate) enum RequestFailure {
    Connection(String),
    Interrupted(String),
    Other(String),
}

impl RequestFailure {
    pub(crate) fn message(&self) -> &str {
        match self {
            Self::Connection(reason) | Self::Interrupted(reason) | Self::Other(reason) => reason,
        }
    }
}

pub(crate) async fn send_api_responses(
    client: &Client,
    body: &Value,
    key: &crate::ApiKey,
) -> Result<Response, SendError> {
    let request = client
        .post("https://api.openai.com/v1/responses")
        .header(reqwest::header::ACCEPT, "text/event-stream")
        .json(body);
    send(key.authorize(request)).await
}

pub(crate) fn client() -> Result<Client, String> {
    client_builder().build().map_err(|error| error.to_string())
}

pub(crate) fn reply_client() -> Result<Client, String> {
    client_builder()
        .read_timeout(RESPONSE_IDLE_TIMEOUT)
        .build()
        .map_err(|error| error.to_string())
}

fn client_builder() -> ClientBuilder {
    Client::builder()
        .https_only(true)
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(15))
}

pub(crate) fn authorize(request: RequestBuilder, credential: &AccessCredential) -> RequestBuilder {
    request
        .bearer_auth(credential.token())
        .header("ChatGPT-Account-Id", &credential.identity().workspace_id)
        .header("originator", "agentelier")
        .header(
            reqwest::header::USER_AGENT,
            concat!("Agentelier/", env!("CARGO_PKG_VERSION")),
        )
}

pub(crate) async fn send(request: RequestBuilder) -> Result<Response, SendError> {
    let response = request.send().await.map_err(|error| {
        let classify = if error.is_connect() {
            RequestFailure::Connection
        } else if error.is_request() || error.is_timeout() {
            RequestFailure::Interrupted
        } else {
            RequestFailure::Other
        };
        transport_failure(error, classify)
    })?;
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let body = response.text().await.map_err(transport_error)?;
    let json = serde_json::from_str::<Value>(&body).ok();
    let detail = json
        .as_ref()
        .and_then(|value| {
            value
                .pointer("/error/message")
                .or_else(|| value.get("detail"))
                .and_then(Value::as_str)
        })
        .unwrap_or(&body);
    let code = json
        .as_ref()
        .and_then(|value| value.pointer("/error/code"))
        .and_then(Value::as_str);
    let code = code.map_or_else(String::new, |code| format!(" ({code})"));
    Err(ModelSendError {
        status: Some(status),
        cause: RequestFailure::Other(format!("HTTP {status}{code} {}", detail.trim())),
    })
}

pub(crate) async fn send_responses(
    client: &Client,
    body: &Value,
    credential: &AccessCredential,
    session_id: Option<&str>,
) -> Result<Response, SendError> {
    let request = client
        .post("https://chatgpt.com/backend-api/codex/responses")
        .header(reqwest::header::ACCEPT, "text/event-stream")
        .json(body);
    // The Codex backend uses this header for session cache affinity.
    let request = if let Some(session_id) = session_id {
        request.header("session-id", session_id)
    } else {
        request
    };
    send(authorize(request, credential)).await
}

pub(crate) async fn read_events<T>(
    response: &mut Response,
    mut handle: impl FnMut(Value) -> Result<Option<T>, SendError>,
) -> Result<T, SendError> {
    let mut buffered = Vec::new();
    let mut data = String::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| transport_failure(error, RequestFailure::Interrupted))?
    {
        buffered.extend_from_slice(&chunk);
        let mut consumed = 0;
        while let Some(end) = buffered[consumed..].iter().position(|byte| *byte == b'\n') {
            let bytes = &buffered[consumed..consumed + end];
            consumed += end + 1;
            let line = std::str::from_utf8(bytes.strip_suffix(b"\r").unwrap_or(bytes))
                .map_err(|error| protocol_error(error.to_string()))?;
            if line.is_empty() && !data.is_empty() {
                let event = decode_event(data.trim_end_matches('\n'))?;
                if let Some(output) = handle(event)? {
                    return Ok(output);
                }
                data.clear();
            } else if let Some(value) = line.strip_prefix("data:") {
                data.push_str(value.strip_prefix(' ').unwrap_or(value));
                data.push('\n');
            }
        }
        buffered.drain(..consumed);
    }
    Err(ModelSendError {
        status: None,
        cause: RequestFailure::Interrupted("模型连接在返回完成事件前结束".to_owned()),
    })
}

fn decode_event(data: &str) -> Result<Value, SendError> {
    if data == "[DONE]" {
        return Err(protocol_error("服务未返回模型完成事件"));
    }
    let event: Value =
        serde_json::from_str(data).map_err(|error| protocol_error(error.to_string()))?;
    if matches!(
        event["type"].as_str(),
        Some("response.failed" | "response.incomplete" | "error")
    ) {
        let reason = [
            "/response/error/message",
            "/error/message",
            "/message",
            "/response/incomplete_details/reason",
        ]
        .into_iter()
        .find_map(|path| event.pointer(path).and_then(Value::as_str))
        .unwrap_or("模型请求失败，服务未提供具体原因");
        return Err(protocol_error(reason));
    }
    Ok(event)
}

pub(crate) fn protocol_error(cause: impl Into<String>) -> SendError {
    ModelSendError {
        status: None,
        cause: RequestFailure::Other(cause.into()),
    }
}

pub(crate) fn transport_error(error: reqwest::Error) -> SendError {
    transport_failure(error, RequestFailure::Other)
}

fn transport_failure(
    error: reqwest::Error,
    classify: impl FnOnce(String) -> RequestFailure,
) -> SendError {
    let mut cause = error.to_string();
    let mut source = error.source();
    while let Some(detail) = source {
        cause.push_str(" — ");
        cause.push_str(&detail.to_string());
        source = detail.source();
    }
    ModelSendError {
        status: error.status(),
        cause: classify(cause),
    }
}

pub(crate) fn request_error(error: ModelRequestError<RequestFailure>) -> String {
    match error {
        ModelRequestError::Access(reason) => reason.to_string(),
        ModelRequestError::Send(reason) => reason.cause.message().to_owned(),
        ModelRequestError::Recovery { rejection, reason } => {
            format!("{}（{reason}）", rejection.cause.message())
        }
    }
}
