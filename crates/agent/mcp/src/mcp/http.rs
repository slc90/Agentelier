use super::connection::ConnectionFailure;
use super::response::{HttpError, ResponseFailure, ResponseGuard};
use futures_util::StreamExt;
use reqwest::header::{HeaderName, HeaderValue};
use rmcp::{
    model::{ClientJsonRpcMessage, ClientNotification, ClientRequest, ServerJsonRpcMessage},
    transport::{
        common::client_side_sse::BoxedSseResponse,
        streamable_http_client::{SseError, StreamableHttpClient, StreamableHttpPostResponse},
    },
};
use std::{collections::HashMap, sync::Arc};

const REDIRECT_LIMIT: usize = 10;

type Headers = HashMap<HeaderName, HeaderValue>;

#[derive(Clone)]
pub(super) struct HttpClient {
    inner: reqwest::Client,
    guard: ResponseGuard,
}

impl HttpClient {
    pub(super) fn new(guard: ResponseGuard) -> Result<Self, reqwest::Error> {
        let inner = reqwest::Client::builder()
            .retry(reqwest::retry::never())
            .pool_max_idle_per_host(0)
            // Keep rmcp's same-origin, method-preserving redirect policy.
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                let status = attempt.status();
                if matches!(
                    status,
                    reqwest::StatusCode::TEMPORARY_REDIRECT
                        | reqwest::StatusCode::PERMANENT_REDIRECT
                ) && attempt.previous().len() <= REDIRECT_LIMIT
                    && attempt
                        .previous()
                        .first()
                        .is_some_and(|url| url.origin() == attempt.url().origin())
                {
                    attempt.follow()
                } else {
                    attempt.stop()
                }
            }))
            .build()?;
        Ok(Self { inner, guard })
    }

    fn checked(&self, stream: BoxedSseResponse) -> BoxedSseResponse {
        let guard = self.guard.clone();
        // rmcp skips undecodable events before the caller can inspect the error.
        stream
            .inspect(move |item| match item {
                Ok(event)
                    if matches!(event.event.as_deref(), None | Some("" | "message"))
                        && let Some(data) = &event.data
                        && !data.is_empty()
                        && serde_json::from_str::<ServerJsonRpcMessage>(data).is_err() =>
                {
                    guard.reject(ResponseFailure::Malformed)
                }
                // The bounded SSE error is private to rmcp, unlike ResponseBodyTooLarge.
                Err(SseError::Body(error))
                    if error
                        .to_string()
                        .starts_with("SSE event exceeded the maximum size of ") =>
                {
                    guard.reject(ResponseFailure::TooLarge)
                }
                Err(SseError::Body(_)) | Ok(_) => {}
                Err(_) => guard.reject(ResponseFailure::Malformed),
            })
            .boxed()
    }
}

impl StreamableHttpClient for HttpClient {
    type Error = reqwest::Error;

    async fn post_message(
        &self,
        uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session_id: Option<Arc<str>>,
        auth_header: Option<String>,
        custom_headers: Headers,
    ) -> Result<StreamableHttpPostResponse, HttpError> {
        // An initialized-notification failure otherwise only closes the worker,
        // losing the HTTP status before the service can classify the handshake.
        let initializing = match &message {
            ClientJsonRpcMessage::Request(request) => {
                matches!(request.request, ClientRequest::InitializeRequest(_))
            }
            ClientJsonRpcMessage::Notification(note) => matches!(
                note.notification,
                ClientNotification::InitializedNotification(_)
            ),
            _ => false,
        };
        let response = self
            .inner
            .post_message(uri, message, session_id, auth_header, custom_headers)
            .await
            .inspect_err(|error| {
                if initializing {
                    self.guard
                        .failure
                        .get_or_init(|| ConnectionFailure::http(error));
                }
            })?;
        Ok(match response {
            StreamableHttpPostResponse::Sse(stream, session) => {
                StreamableHttpPostResponse::Sse(self.checked(stream), session)
            }
            other => other,
        })
    }

    async fn get_stream(
        &self,
        uri: Arc<str>,
        session_id: Option<Arc<str>>,
        last_event_id: Option<String>,
        auth_header: Option<String>,
        custom_headers: Headers,
    ) -> Result<BoxedSseResponse, HttpError> {
        let stream = self
            .inner
            .get_stream(uri, session_id, last_event_id, auth_header, custom_headers)
            .await?;
        Ok(self.checked(stream))
    }

    async fn delete_session(
        &self,
        uri: Arc<str>,
        session_id: Arc<str>,
        auth_header: Option<String>,
        custom_headers: Headers,
    ) -> Result<(), HttpError> {
        self.inner
            .delete_session(uri, session_id, auth_header, custom_headers)
            .await
    }
}
