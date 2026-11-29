use super::{AccessCredential, AccessError, Agent};
use reqwest::StatusCode;

#[cfg(test)]
mod tests;

#[derive(Debug, PartialEq, Eq)]
pub struct ModelSendError<E> {
    pub status: Option<StatusCode>,
    pub cause: E,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ModelRequestError<E> {
    Access(AccessError),
    Send(ModelSendError<E>),
    Recovery {
        rejection: ModelSendError<E>,
        reason: AccessError,
    },
}

#[derive(Default)]
pub struct OutputBoundary {
    started: bool,
}

impl OutputBoundary {
    pub fn mark_started(&mut self) {
        self.started = true;
    }
}

impl Agent {
    pub async fn send_model_request<Request, Response, E>(
        &self,
        request: &Request,
        send: impl AsyncFnMut(
            &Request,
            &AccessCredential,
            &mut OutputBoundary,
        ) -> Result<Response, ModelSendError<E>>,
    ) -> Result<Response, ModelRequestError<E>> {
        self.send_model_with(request, send, async |rejected| {
            self.recover_credential(rejected).await
        })
        .await
    }

    async fn send_model_with<Request, Response, E>(
        &self,
        request: &Request,
        mut send: impl AsyncFnMut(
            &Request,
            &AccessCredential,
            &mut OutputBoundary,
        ) -> Result<Response, ModelSendError<E>>,
        recover: impl AsyncFnOnce(&AccessCredential) -> Result<AccessCredential, AccessError>,
    ) -> Result<Response, ModelRequestError<E>> {
        let initial = self
            .access_credential()
            .await
            .map_err(ModelRequestError::Access)?;
        let mut output = OutputBoundary::default();
        let rejection = match send(request, &initial, &mut output).await {
            Ok(response) => return Ok(response),
            Err(reason) if reason.status == Some(StatusCode::UNAUTHORIZED) && !output.started => {
                reason
            }
            Err(reason) => return Err(ModelRequestError::Send(reason)),
        };
        let updated = match recover(&initial).await {
            Ok(credential) => credential,
            Err(reason) => return Err(ModelRequestError::Recovery { rejection, reason }),
        };
        send(request, &updated, &mut output)
            .await
            .map_err(ModelRequestError::Send)
    }
}
