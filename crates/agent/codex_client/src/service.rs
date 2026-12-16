use agentelier_agent_account::{AccessCredential, ModelRequestError, ModelSendError};
use agentelier_agent_models::ChatChannel;
use reqwest::{Client, ClientBuilder, RequestBuilder, Response, redirect::Policy};
use serde::Serialize;
use serde_json::Value;
use std::{
    error::Error,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant, SystemTime},
};

pub(crate) const RESPONSE_IDLE_TIMEOUT: Duration = Duration::from_mins(5);
const MIN_COMPRESS_BYTES: usize = 4096;
const REQUEST_COMPRESSION_LEVEL: i32 = 3;

pub(crate) fn endpoint(channel: ChatChannel) -> &'static str {
    match channel {
        ChatChannel::Codex => "https://chatgpt.com/backend-api/codex/responses",
        ChatChannel::Api => "https://api.openai.com/v1/responses",
    }
}

pub(crate) type SendError = ModelSendError<RequestFailure>;

pub(crate) enum RequestFailure {
    Connection(String),
    Interrupted(String),
    Transient {
        message: String,
        retry_after: Option<Duration>,
    },
    ContextLengthExceeded,
    Other(String),
}

impl RequestFailure {
    fn rejection(
        code: Option<&str>,
        detail: String,
        status: Option<u16>,
        retry_after: Option<Duration>,
    ) -> Self {
        match code {
            Some("context_length_exceeded" | "context_window_exceeded") => {
                Self::ContextLengthExceeded
            }
            _ if matches!(status, Some(408 | 500 | 502 | 503 | 504))
                || (status == Some(429)
                    && retry_after.is_some()
                    && matches!(
                        code,
                        None | Some("rate_limit_exceeded" | "server_overloaded")
                    )) =>
            {
                Self::Transient {
                    message: detail,
                    retry_after,
                }
            }
            _ => Self::Other(detail),
        }
    }

    pub(crate) fn message(&self) -> &str {
        match self {
            Self::ContextLengthExceeded => "服务端报告模型上下文已满。",
            Self::Transient { message, .. } => message,
            Self::Connection(reason) | Self::Interrupted(reason) | Self::Other(reason) => reason,
        }
    }
}

pub(crate) struct StreamRequest {
    template: RequestBuilder,
    id: u64,
}

#[derive(Clone, Copy)]
struct StreamStart {
    id: u64,
    sent: Instant,
}

pub(crate) fn response_request(
    client: &Client,
    channel: ChatChannel,
    payload: &impl Serialize,
    session: Option<&str>,
) -> StreamRequest {
    static NEXT_ID: AtomicU64 = AtomicU64::new(1);
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let start = Instant::now();
    let bytes = serde_json::to_vec(payload)
        .unwrap_or_else(|error| panic!("Cannot encode model request: {error}"));
    let body_bytes = bytes.len();
    let mut template = client
        .post(endpoint(channel))
        .header(reqwest::header::ACCEPT, "text/event-stream")
        .header(reqwest::header::CONTENT_TYPE, "application/json");
    let bytes = if channel == ChatChannel::Codex && body_bytes >= MIN_COMPRESS_BYTES {
        let encoded = zstd::bulk::compress(&bytes, REQUEST_COMPRESSION_LEVEL)
            .unwrap_or_else(|error| panic!("Failed to compress Codex request: {error}"));
        if encoded.len() < body_bytes {
            template = template.header(reqwest::header::CONTENT_ENCODING, "zstd");
            encoded
        } else {
            bytes
        }
    } else {
        bytes
    };
    tracing::debug!(
        request = id,
        ?channel,
        ?session,
        body_bytes,
        wire_bytes = bytes.len(),
        serialize_ms = start.elapsed().as_millis(),
        "已序列化模型请求"
    );
    template = template.body(bytes);
    if channel == ChatChannel::Codex
        && let Some(session) = session
    {
        template = template.header("session-id", session);
    }
    StreamRequest { template, id }
}

pub(crate) async fn send_stream(
    request: &StreamRequest,
    authorize: impl FnOnce(RequestBuilder) -> RequestBuilder,
) -> Result<Response, SendError> {
    // Credentials may change during recovery. Only the immutable body is shared.
    let template = request
        .template
        .try_clone()
        .unwrap_or_else(|| panic!("Buffered model request cannot be cloned"));
    let builder = authorize(template);
    let start = StreamStart {
        id: request.id,
        sent: Instant::now(),
    };
    let mut response = send("responses", builder).await?;
    tracing::debug!(request = start.id, headers_ms = start.sent.elapsed().as_millis(),
        request_id = response.headers().get("x-request-id").and_then(|v| v.to_str().ok()), http = ?response.version(), "已收到模型响应头");
    response.extensions_mut().insert(start);
    Ok(response)
}

pub(crate) fn client() -> Result<Client, String> {
    client_builder().build().map_err(|error| error.to_string())
}

pub(crate) fn reply_client() -> Result<Client, String> {
    client_builder()
        .pool_idle_timeout(Duration::from_mins(3))
        .tcp_keepalive(Duration::from_secs(30))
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

pub(crate) async fn send(operation: &str, request: RequestBuilder) -> Result<Response, SendError> {
    let started = Instant::now();
    let response = request.send().await.map_err(|error| {
        tracing::debug!(
            operation,
            elapsed_ms = started.elapsed().as_millis(),
            timeout = error.is_timeout(),
            connect = error.is_connect(),
            "HTTP 请求未收到响应头"
        );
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
    let request_id = response
        .headers()
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let retry_after = response
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(retry_delay);
    let body = response
        .text()
        .await
        .inspect_err(|_| {
            tracing::error!(operation, %status, ?request_id, "读取 HTTP 错误响应失败");
        })
        .map_err(transport_error)?;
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
    tracing::warn!(operation, %status, ?request_id, code, elapsed_ms = started.elapsed().as_millis(), json = json.is_some(), "服务拒绝 HTTP 请求");
    let label = code.map_or_else(String::new, |code| format!(" ({code})"));
    Err(ModelSendError {
        status: Some(status),
        cause: RequestFailure::rejection(
            code,
            format!("HTTP {status}{label} {}", detail.trim()),
            Some(status.as_u16()),
            retry_after,
        ),
    })
}

fn retry_delay(value: &str) -> Option<Duration> {
    if let Ok(seconds) = value.trim().parse::<u64>() {
        return Some(Duration::from_secs(seconds));
    }
    let deadline = httpdate::parse_http_date(value).ok()?;
    Some(
        deadline
            .duration_since(SystemTime::now())
            .unwrap_or_default(),
    )
}

pub(crate) async fn read_events<T>(
    response: &mut Response,
    mut handle: impl FnMut(Value) -> Result<Option<T>, SendError>,
) -> Result<T, SendError> {
    let start = *response
        .extensions()
        .get::<StreamStart>()
        .unwrap_or_else(|| panic!("Model stream is missing request timing"));
    let mut first_event = None;
    let mut reported = false;
    let mut last_event = start.sent;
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
                let event = decode_event(data.trim_end_matches('\n')).inspect_err(|_| {
                    tracing::error!(
                        request = start.id,
                        event_bytes = data.len(),
                        elapsed_ms = start.sent.elapsed().as_millis(),
                        "无法解析模型事件流"
                    );
                })?;
                let event = check_event(
                    event,
                    "sse",
                    start.sent.elapsed(),
                    last_event.elapsed(),
                    start.id,
                )?;
                last_event = Instant::now();
                let first_event_ms =
                    *first_event.get_or_insert_with(|| start.sent.elapsed().as_millis());
                if !reported {
                    let kind = match event["type"].as_str() {
                        Some("response.output_text.delta" | "response.refusal.delta") => {
                            Some("text")
                        }
                        Some("response.output_item.added")
                            if event["item"]["type"] == "function_call" =>
                        {
                            Some("tool")
                        }
                        Some("response.completed") => Some("completion"),
                        _ => None,
                    };
                    if let Some(kind) = kind {
                        reported = true;
                        tracing::debug!(
                            request = start.id,
                            first_event_ms,
                            first_output_ms = start.sent.elapsed().as_millis(),
                            kind,
                            "已收到模型首段输出"
                        );
                    }
                }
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
    tracing::warn!(
        request = start.id,
        elapsed_ms = start.sent.elapsed().as_millis(),
        reported,
        buffered_bytes = buffered.len(),
        "事件流提前结束"
    );
    Err(ModelSendError {
        status: None,
        cause: RequestFailure::Interrupted("模型连接在返回完成事件前结束".to_owned()),
    })
}

fn decode_event(data: &str) -> Result<Value, SendError> {
    if data == "[DONE]" {
        return Err(protocol_error("服务未返回模型完成事件"));
    }
    serde_json::from_str(data).map_err(|error| protocol_error(error.to_string()))
}

pub(crate) fn check_event(
    event: Value,
    transport: &str,
    elapsed: Duration,
    event_gap: Duration,
    correlation: impl std::fmt::Display,
) -> Result<Value, SendError> {
    if matches!(
        event["type"].as_str(),
        Some("response.failed" | "response.incomplete" | "error")
    ) {
        // Never log the raw event or error message: either may contain prompt data.
        let error = event.pointer("/response/error").unwrap_or(&event["error"]);
        tracing::error!(
            transport, %correlation, event_gap_ms = event_gap.as_millis(),
            elapsed_ms = elapsed.as_millis(),
            event_type = event["type"].as_str(),
            status = event["status"].as_u64(),
            error_code = error["code"].as_str(),
            error_type = error["type"].as_str(),
            request_id = event["request_id"]
                .as_str()
                .or_else(|| error["request_id"].as_str()),
            response_id = event
                .pointer("/response/id")
                .and_then(serde_json::Value::as_str),
            incomplete_reason = event
                .pointer("/response/incomplete_details/reason")
                .and_then(serde_json::Value::as_str),
            "模型服务返回失败事件"
        );
        let code = error["code"]
            .as_str()
            .or_else(|| event["code"].as_str())
            .or_else(|| {
                event
                    .pointer("/response/incomplete_details/reason")
                    .and_then(Value::as_str)
            });
        let reason = [
            "/response/error/message",
            "/error/message",
            "/message",
            "/response/incomplete_details/reason",
        ]
        .into_iter()
        .find_map(|path| event.pointer(path).and_then(Value::as_str))
        .unwrap_or("模型请求失败，服务未提供具体原因");
        let status = event["status"]
            .as_u64()
            .and_then(|value| u16::try_from(value).ok());
        let retry_after = [&event["headers"], &error["headers"]]
            .into_iter()
            .filter_map(Value::as_object)
            .flat_map(|headers| headers.iter())
            .find_map(|(key, value)| {
                if !key.eq_ignore_ascii_case("retry-after") {
                    return None;
                }
                value
                    .as_str()
                    .and_then(retry_delay)
                    .or_else(|| value.as_u64().map(Duration::from_secs))
            });
        return Err(ModelSendError {
            status: None,
            cause: RequestFailure::rejection(code, reason.to_owned(), status, retry_after),
        });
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
    tracing::debug!(status = ?error.status(), timeout = error.is_timeout(), connect = error.is_connect(), decode = error.is_decode(), body = error.is_body(), host = error.url().and_then(|url| url.host_str()), "HTTP 传输或响应解析失败");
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
