use agentelier_agent_account::{AccessCredential, ModelRequestError, ModelSendError};
use reqwest::{Client, RequestBuilder, Response, redirect::Policy};
use serde_json::Value;
use std::{error::Error, time::Duration};

pub(crate) fn client() -> Result<Client, String> {
    Client::builder()
        .https_only(true)
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(15))
        .build()
        .map_err(|error| error.to_string())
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

pub(crate) async fn send(request: RequestBuilder) -> Result<Response, ModelSendError<String>> {
    let response = request.send().await.map_err(transport_error)?;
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
    Err(ModelSendError {
        status: Some(status),
        cause: format!("HTTP {status} {}", detail.trim()),
    })
}

pub(crate) async fn send_responses(
    client: &Client,
    body: &Value,
    credential: &AccessCredential,
) -> Result<Response, ModelSendError<String>> {
    let request = client
        .post("https://chatgpt.com/backend-api/codex/responses")
        .header(reqwest::header::ACCEPT, "text/event-stream")
        .json(body);
    send(authorize(request, credential)).await
}

pub(crate) async fn read_events<T>(
    mut response: Response,
    mut handle: impl FnMut(Value) -> Result<Option<T>, ModelSendError<String>>,
) -> Result<T, ModelSendError<String>> {
    let mut buffered = Vec::new();
    let mut data = String::new();
    while let Some(chunk) = response.chunk().await.map_err(transport_error)? {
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
    Err(protocol_error("模型连接在返回完成事件前结束"))
}

fn decode_event(data: &str) -> Result<Value, ModelSendError<String>> {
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

pub(crate) fn protocol_error(cause: impl Into<String>) -> ModelSendError<String> {
    ModelSendError {
        status: None,
        cause: cause.into(),
    }
}

pub(crate) fn transport_error(error: reqwest::Error) -> ModelSendError<String> {
    let mut cause = error.to_string();
    let mut source = error.source();
    while let Some(detail) = source {
        cause.push_str(" — ");
        cause.push_str(&detail.to_string());
        source = detail.source();
    }
    ModelSendError {
        status: error.status(),
        cause,
    }
}

pub(crate) fn request_error(error: ModelRequestError<String>) -> String {
    match error {
        ModelRequestError::Access(reason) => reason.to_string(),
        ModelRequestError::Send(reason) => reason.cause,
        ModelRequestError::Recovery { rejection, reason } => {
            format!("{}（{reason}）", rejection.cause)
        }
    }
}
