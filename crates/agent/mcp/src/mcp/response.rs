use super::connection::ConnectionFailure;
use rmcp::{service::ServiceError, transport::streamable_http_client::StreamableHttpError};
use std::sync::{Arc, OnceLock};
use tokio_util::sync::CancellationToken;

pub(super) type HttpError = StreamableHttpError<reqwest::Error>;

#[derive(Clone, Copy)]
pub(super) enum ResponseFailure {
    TooLarge,
    Malformed,
}

impl ResponseFailure {
    pub(super) fn message(self) -> &'static str {
        match self {
            Self::TooLarge => "MCP 响应过大，已拒绝整个响应。",
            Self::Malformed => "MCP 响应格式错误或内容不完整，已拒绝整个响应。",
        }
    }
}

// A broken stream frame cannot reliably be attributed to a particular request.
// Stop only that transport and preserve its first failure for in-flight requests.
#[derive(Clone)]
pub(super) struct ResponseGuard {
    pub(super) stop: CancellationToken,
    pub(super) failure: Arc<OnceLock<ConnectionFailure>>,
}

impl ResponseGuard {
    pub(super) fn new(cancel: &CancellationToken) -> Self {
        Self {
            stop: cancel.child_token(),
            failure: Arc::default(),
        }
    }

    pub(super) fn reject(&self, failure: ResponseFailure) {
        self.failure
            .get_or_init(|| ConnectionFailure::permanent(failure.message().to_owned()));
        self.stop.cancel();
    }

    pub(super) fn reason(&self) -> Option<&str> {
        self.failure.get().map(|failure| failure.reason.as_str())
    }
}

pub(super) fn http_error(error: &HttpError) -> String {
    match error {
        HttpError::ResponseBodyTooLarge { .. } => ResponseFailure::TooLarge.message().to_owned(),
        HttpError::UnexpectedServerResponse(detail) if detail.starts_with("HTTP ") => {
            // rmcp includes a diagnostic body prefix after the status. Do not forward it.
            let status = detail.split_once(':').map_or("HTTP", |(status, _)| status);
            format!("MCP 服务返回错误：{status}。")
        }
        HttpError::UnexpectedServerResponse(_)
        | HttpError::Deserialize(_)
        | HttpError::UnexpectedContentType(_)
        | HttpError::UnexpectedEndOfStream => ResponseFailure::Malformed.message().to_owned(),
        HttpError::Client(source) if source.is_timeout() => "MCP HTTP 请求超时。".to_owned(),
        HttpError::Client(source) if source.is_connect() => "无法连接 MCP HTTP 服务。".to_owned(),
        HttpError::Client(source) if source.is_body() || source.is_decode() => {
            ResponseFailure::Malformed.message().to_owned()
        }
        HttpError::Client(_) => "MCP HTTP 网络请求失败。".to_owned(),
        _ => error.to_string(),
    }
}

pub(super) fn request_error(error: &ServiceError) -> String {
    match error {
        ServiceError::UnexpectedResponse => ResponseFailure::Malformed.message().to_owned(),
        ServiceError::TransportSend(send)
            if let Some(http) = send.error.downcast_ref::<HttpError>() =>
        {
            http_error(http)
        }
        _ => error.to_string(),
    }
}
