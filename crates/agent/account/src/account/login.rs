use super::{AccessError, Account, AccountHandle, AccountUnavailable, State};
use agentelier_agent_codex_oauth::{
    AuthorizationError, BrowserAuthorization, CodexAccountSummary, CodexCredentials,
    CredentialStore, CredentialStoreError, unix_time,
};
use std::{fmt, path::PathBuf};
use tokio_util::sync::CancellationToken;
use tracing::{debug, error, info, warn};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginError {
    Busy,
    Cancelled,
    Authorization(AuthorizationError),
    Save(CredentialStoreError),
}

impl fmt::Display for LoginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Busy => f.write_str("已有 Codex 登录操作正在进行"),
            Self::Cancelled => f.write_str("已取消 Codex 登录"),
            Self::Authorization(reason) => reason.fmt(f),
            Self::Save(reason) => write!(f, "登录凭据保存失败（{reason}）"),
        }
    }
}

impl std::error::Error for LoginError {}

pub(super) struct ActiveLogin {
    operation_id: u64,
    cancellation: CancellationToken,
    committing: bool,
}

pub struct LoginAttempt {
    agent: AccountHandle,
    operation_id: u64,
    directory: PathBuf,
    cancellation: CancellationToken,
    released: bool,
}

impl AccountHandle {
    pub fn begin_login(
        &self,
        operation_id: u64,
        directory: PathBuf,
        cancellation: CancellationToken,
    ) -> Result<LoginAttempt, LoginError> {
        let mut state = self.state();
        if cancellation.is_cancelled() {
            return Err(LoginError::Cancelled);
        }
        if state.login.is_some() {
            return Err(LoginError::Busy);
        }
        state.login = Some(ActiveLogin {
            operation_id,
            cancellation: cancellation.clone(),
            committing: false,
        });
        Ok(LoginAttempt {
            agent: self.clone(),
            operation_id,
            directory,
            cancellation,
            released: false,
        })
    }

    pub fn cancel_login(&self, operation_id: u64) -> bool {
        let state = self.state();
        state
            .login
            .as_ref()
            .is_some_and(|login| login.operation_id == operation_id && login.cancel())
    }

    pub fn cancel_active_login(&self) {
        if let Some(login) = &self.state().login {
            login.cancel();
        }
    }
}

impl ActiveLogin {
    fn cancel(&self) -> bool {
        if self.committing || self.cancellation.is_cancelled() {
            return false;
        }
        debug!(
            operation_id = self.operation_id,
            "已向当前 Codex 登录操作发出取消信号"
        );
        self.cancellation.cancel();
        true
    }
}

impl LoginAttempt {
    pub async fn run(self, on_link: impl FnOnce(&str)) -> Result<CodexAccountSummary, LoginError> {
        let operation_id = self.operation_id;
        match self.try_saved_credentials().await {
            Ok(Some(summary)) => {
                info!(operation_id, "已使用所选目录中的 Codex 凭据登录");
                return Ok(summary);
            }
            Ok(None) => (),
            Err(reason) => warn!(operation_id, %reason, "所选目录中的 Codex 凭据无法用于登录"),
        }
        let authorization = self.authorize(on_link).await;
        let result = self.finish(authorization).await;
        match &result {
            Ok(_) => info!(operation_id, "已保存 Codex 凭据并完成登录"),
            Err(LoginError::Cancelled) => info!(operation_id, "Codex 登录已取消"),
            Err(reason) => error!(operation_id, %reason, "Codex 登录未能完成"),
        }
        result
    }

    async fn try_saved_credentials(&self) -> Result<Option<CodexAccountSummary>, AccessError> {
        let store = CredentialStore::new(self.directory.clone());
        let Some(credentials) = tokio::task::spawn_blocking(move || store.load())
            .await
            .unwrap_or_else(|reason| panic!("Codex login credential read task failed: {reason}"))
            .map_err(|reason| AccessError::Unavailable(AccountUnavailable::Restore(reason)))?
        else {
            return Ok(None);
        };
        if self.cancellation.is_cancelled() {
            return Ok(None);
        }
        let replacement =
            if credentials.expires_at() <= unix_time().map_err(|_| AccessError::Clock)? {
                Some(credentials.renew().await.map_err(AccessError::Refresh)?)
            } else {
                None
            };
        let agent = self.agent.clone();
        let directory = self.directory.clone();
        let operation_id = self.operation_id;
        tokio::task::spawn_blocking(move || {
            let _writer = agent.account_writer();
            let credentials = if let Some(replacement) = replacement {
                // Persist a rotated token even if the login was cancelled during renewal.
                if !CredentialStore::new(directory.clone())
                    .replace_if_current(&credentials, &replacement)
                    .map_err(AccessError::Save)?
                {
                    return Err(AccessError::Unavailable(
                        AccountUnavailable::CredentialsChanged,
                    ));
                }
                replacement
            } else {
                credentials
            };
            if credentials.expires_at() <= unix_time().map_err(|_| AccessError::Clock)? {
                return Err(AccessError::Expired);
            }
            let mut state = agent.state();
            if begin_commit(&mut state, operation_id).is_err() {
                return Ok(None);
            }
            let summary = credentials.summary().clone();
            state.replace_account(Some(directory), Account::SignedIn(credentials));
            Ok(Some(summary))
        })
        .await
        .unwrap_or_else(|reason| panic!("Codex saved login commit task failed: {reason}"))
    }

    async fn authorize(
        &self,
        on_link: impl FnOnce(&str),
    ) -> Result<CodexCredentials, AuthorizationError> {
        if self.cancellation.is_cancelled() {
            return Err(AuthorizationError::Cancelled);
        }
        let authorization = BrowserAuthorization::start(self.operation_id).await?;
        if self.cancellation.is_cancelled() {
            return Err(AuthorizationError::Cancelled);
        }
        on_link(authorization.authorization_url());
        authorization.complete(&self.cancellation).await
    }

    async fn finish(
        mut self,
        result: Result<CodexCredentials, AuthorizationError>,
    ) -> Result<CodexAccountSummary, LoginError> {
        let credentials = match result {
            Ok(credentials) => credentials,
            Err(reason) => {
                let cancelled = self.release() || reason == AuthorizationError::Cancelled;
                return Err(if cancelled {
                    LoginError::Cancelled
                } else {
                    LoginError::Authorization(reason)
                });
            }
        };
        tokio::task::spawn_blocking(move || self.commit(credentials))
            .await
            .unwrap_or_else(|reason| panic!("Codex login commit task failed: {reason}"))
    }

    fn commit(self, credentials: CodexCredentials) -> Result<CodexAccountSummary, LoginError> {
        let _writer = self.agent.account_writer();
        begin_commit(&mut self.agent.state(), self.operation_id)?;
        let store = CredentialStore::new(self.directory.clone());
        store.save(&credentials).map_err(LoginError::Save)?;
        let summary = credentials.summary().clone();
        self.agent
            .state()
            .replace_account(Some(self.directory.clone()), Account::SignedIn(credentials));
        Ok(summary)
    }

    fn release(&mut self) -> bool {
        let mut state = self.agent.state();
        let active = state
            .login
            .take()
            .unwrap_or_else(|| panic!("Codex login lost its operation"));
        assert_eq!(active.operation_id, self.operation_id);
        self.released = true;
        active.cancellation.is_cancelled()
    }
}

fn begin_commit(state: &mut State, operation_id: u64) -> Result<(), LoginError> {
    let active = state
        .login
        .as_mut()
        .unwrap_or_else(|| panic!("Codex login commit lost its operation"));
    assert_eq!(active.operation_id, operation_id);
    if active.cancellation.is_cancelled() {
        return Err(LoginError::Cancelled);
    }
    active.committing = true;
    Ok(())
}

impl Drop for LoginAttempt {
    fn drop(&mut self) {
        if !self.released {
            self.release();
        }
    }
}
