use super::{Account, AccountUnavailable, Agent};
use crate::codex_oauth::{
    CodexCredentials, CodexIdentity, CredentialStore, CredentialStoreError, RefreshError, unix_time,
};
use std::{fmt, future::Future, path::PathBuf};
use tokio::sync::watch;

#[cfg(test)]
mod tests;

#[derive(Clone, PartialEq, Eq)]
pub struct AccessCredential {
    revision: u64,
    identity: CodexIdentity,
    token: String,
}

impl AccessCredential {
    pub fn identity(&self) -> &CodexIdentity {
        &self.identity
    }

    pub fn token(&self) -> &str {
        &self.token
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessError {
    SignedOut,
    Unavailable(AccountUnavailable),
    AccountChanged,
    Unchanged,
    Clock,
    Expired,
    Refresh(RefreshError),
    Save(CredentialStoreError),
}

impl fmt::Display for AccessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SignedOut => f.write_str("尚未登录 Codex"),
            Self::Unavailable(reason) => reason.fmt(f),
            Self::AccountChanged => f.write_str("当前 Codex 登录已变化"),
            Self::Unchanged => f.write_str("续期未更换被拒绝的访问凭据"),
            Self::Clock => f.write_str("无法确定 Codex 凭据的有效期"),
            Self::Expired => f.write_str("续期未取得有效的 Codex 访问凭据"),
            Self::Refresh(reason) => reason.fmt(f),
            Self::Save(reason) => write!(f, "续期凭据保存失败（{reason}）"),
        }
    }
}

impl std::error::Error for AccessError {}

type RenewalResult = Result<AccessCredential, AccessError>;
type RenewalReceiver = watch::Receiver<Option<RenewalResult>>;

#[derive(Default)]
pub(super) struct RenewalState {
    pending_save: Option<CodexCredentials>,
    running: Option<RenewalReceiver>,
}

struct Renewal {
    revision: u64,
    directory: PathBuf,
    previous: CodexCredentials,
    pending_save: Option<CodexCredentials>,
}

impl Agent {
    pub async fn access_credential(&self) -> Result<AccessCredential, AccessError> {
        self.access_with(None, |previous| async move { previous.renew().await })
            .await
    }

    pub(super) async fn recover_credential(&self, rejected: &AccessCredential) -> RenewalResult {
        self.access_with(
            Some(rejected),
            |previous| async move { previous.renew().await },
        )
        .await
    }

    pub(super) async fn access_with<F, Exchange>(
        &self,
        rejected: Option<&AccessCredential>,
        exchange: F,
    ) -> RenewalResult
    where
        F: FnOnce(CodexCredentials) -> Exchange + Send + 'static,
        Exchange: Future<Output = Result<CodexCredentials, RefreshError>> + Send + 'static,
    {
        let mut receiver = {
            let mut state = self.state();
            if rejected.is_some_and(|rejected| rejected.revision != state.revision) {
                return Err(AccessError::AccountChanged);
            }
            let credentials = match &state.account {
                Account::SignedOut => return Err(AccessError::SignedOut),
                Account::Unavailable(reason) => return Err(AccessError::Unavailable(*reason)),
                Account::SignedIn(credentials) => credentials,
            };
            if credentials.expires_at() > unix_time().map_err(|_| AccessError::Clock)?
                && state.renewal.pending_save.is_none()
                && rejected.is_none_or(|rejected| rejected.token != credentials.access_token())
            {
                return Ok(access(state.revision, credentials));
            }
            if let Some(running) = &state.renewal.running {
                running.clone()
            } else {
                let (send, receive) = watch::channel(None);
                let renewal = Renewal {
                    revision: state.revision,
                    directory: state.directory.clone().unwrap_or_else(|| {
                        panic!("Signed-in account lost its credential directory")
                    }),
                    previous: credentials.clone(),
                    pending_save: state.renewal.pending_save.take(),
                };
                state.renewal.running = Some(receive.clone());
                let agent = self.clone();
                drop(tokio::spawn(async move {
                    let result = renewal.run(agent, exchange).await;
                    send.send_replace(Some(result));
                }));
                receive
            }
        };
        let result = receiver
            .wait_for(Option::is_some)
            .await
            .unwrap_or_else(|_| panic!("Codex renewal result sender disappeared"));
        let updated = result
            .as_ref()
            .unwrap_or_else(|| panic!("Codex renewal result is missing"))
            .clone()?;
        if self.state().revision != updated.revision {
            return Err(AccessError::AccountChanged);
        }
        if let Some(rejected) = rejected {
            if rejected.revision != updated.revision || rejected.identity != updated.identity {
                return Err(AccessError::AccountChanged);
            }
            if rejected.token == updated.token {
                return Err(AccessError::Unchanged);
            }
        }
        Ok(updated)
    }
}

impl Renewal {
    async fn run<F, Exchange>(mut self, agent: Agent, exchange: F) -> RenewalResult
    where
        F: FnOnce(CodexCredentials) -> Exchange,
        Exchange: Future<Output = Result<CodexCredentials, RefreshError>>,
    {
        let replacement = match self.pending_save.take() {
            Some(credentials) => Ok(credentials),
            None => exchange(self.previous.clone()).await,
        };
        tokio::task::spawn_blocking(move || self.finish(&agent, replacement))
            .await
            .unwrap_or_else(|reason| panic!("Codex renewal commit task failed: {reason}"))
    }

    fn finish(
        self,
        agent: &Agent,
        replacement: Result<CodexCredentials, RefreshError>,
    ) -> RenewalResult {
        let _writer = agent.account_writer();
        if agent.state().revision != self.revision {
            return Err(AccessError::AccountChanged);
        }
        let replacement = match replacement {
            Ok(value) => value,
            Err(reason @ (RefreshError::Reauthorize | RefreshError::IdentityChanged)) => {
                let unavailable = AccountUnavailable::Refresh(reason);
                agent
                    .state()
                    .replace_account(Some(self.directory), Account::Unavailable(unavailable));
                return Err(AccessError::Unavailable(unavailable));
            }
            Err(reason) => {
                agent.state().renewal.running = None;
                return Err(AccessError::Refresh(reason));
            }
        };
        let store = CredentialStore::new(self.directory.clone());
        let saved = store.replace_if_current(&self.previous, &replacement);
        let mut state = agent.state();
        state.renewal.running = None;
        match saved {
            Ok(true) => {
                let usable = access(self.revision, &replacement);
                let expires_at = replacement.expires_at();
                state.account = Account::SignedIn(replacement);
                if expires_at <= unix_time().map_err(|_| AccessError::Clock)? {
                    return Err(AccessError::Expired);
                }
                Ok(usable)
            }
            Ok(false) => {
                let reason = AccountUnavailable::CredentialsChanged;
                state.replace_account(Some(self.directory), Account::Unavailable(reason));
                Err(AccessError::Unavailable(reason))
            }
            Err(reason) => {
                state.renewal.pending_save = Some(replacement);
                Err(AccessError::Save(reason))
            }
        }
    }
}

fn access(revision: u64, credentials: &CodexCredentials) -> AccessCredential {
    AccessCredential {
        revision,
        identity: credentials.summary().identity.clone(),
        token: credentials.access_token().to_owned(),
    }
}
