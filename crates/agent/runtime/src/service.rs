use crate::account::{AccessCredential, ModelRequestError, ModelSendError};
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
