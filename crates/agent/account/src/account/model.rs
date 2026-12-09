use super::{AccessCredential, AccessError, AccountBinding, AccountHandle};
use reqwest::StatusCode;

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

impl AccountHandle {
    pub async fn send_model_request<Request, Response, E>(
        &self,
        request: &Request,
        send: impl AsyncFnMut(
            &Request,
            &AccessCredential,
            &mut OutputBoundary,
        ) -> Result<Response, ModelSendError<E>>,
    ) -> Result<Response, ModelRequestError<E>> {
        self.send_bound_model_request(None, request, send).await
    }

    pub async fn send_bound_model_request<Request, Response, E>(
        &self,
        binding: Option<AccountBinding>,
        request: &Request,
        mut send: impl AsyncFnMut(
            &Request,
            &AccessCredential,
            &mut OutputBoundary,
        ) -> Result<Response, ModelSendError<E>>,
    ) -> Result<Response, ModelRequestError<E>> {
        let initial = self
            .usable_credential(binding, None)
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
        let updated = match self.recover_credential(&initial).await {
            Ok(credential) => credential,
            Err(reason) => return Err(ModelRequestError::Recovery { rejection, reason }),
        };
        send(request, &updated, &mut output)
            .await
            .map_err(ModelRequestError::Send)
    }
}
