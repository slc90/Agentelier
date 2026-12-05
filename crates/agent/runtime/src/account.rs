use agentelier_agent_codex_oauth::{
    CodexAccountSummary, CodexCredentials, CredentialStore, CredentialStoreError, RefreshError,
};
use std::{
    fmt,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
};
use tracing::info;

mod login;
pub use login::{LoginAttempt, LoginError};
mod model;
pub use model::{ModelRequestError, ModelSendError, OutputBoundary};
mod renewal;
pub use renewal::{AccessCredential, AccessError};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountUnavailable {
    Restore(CredentialStoreError),
    Refresh(RefreshError),
    CredentialsChanged,
}

impl fmt::Display for AccountUnavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Restore(reason) => reason.fmt(f),
            Self::Refresh(reason) => reason.fmt(f),
            Self::CredentialsChanged => f.write_str("本地登录凭据已变化，请重新登录"),
        }
    }
}

impl std::error::Error for AccountUnavailable {}

#[derive(Clone, PartialEq, Eq)]
pub enum AccountState {
    SignedOut,
    SignedIn(CodexAccountSummary),
    Unavailable(AccountUnavailable),
}

#[derive(Default)]
enum Account {
    #[default]
    SignedOut,
    SignedIn(CodexCredentials),
    Unavailable(AccountUnavailable),
}

#[derive(Default)]
struct State {
    account: Account,
    directory: Option<PathBuf>,
    login: Option<login::ActiveLogin>,
    revision: u64,
    renewal: renewal::RenewalState,
}

#[derive(Clone, Default)]
pub struct Agent {
    state: Arc<Mutex<State>>,
    account_writer: Arc<Mutex<()>>,
    pub(crate) model_catalog: Arc<Mutex<Vec<agentelier_agent_models::Model>>>,
}

impl Agent {
    pub fn restore(&self, directory: Option<PathBuf>) -> AccountState {
        let _writer = self.account_writer();
        let credentials = match &directory {
            Some(directory) => CredentialStore::new(directory.clone()).load(),
            None => Ok(None),
        };
        let account = match credentials {
            Ok(Some(credentials)) => {
                info!("已恢复 Codex 账号");
                Account::SignedIn(credentials)
            }
            Ok(None) => {
                info!("启动恢复未找到已登录的 Codex 账号");
                Account::SignedOut
            }
            Err(reason) => {
                tracing::error!(%reason, "无法恢复 Codex 账号");
                Account::Unavailable(AccountUnavailable::Restore(reason))
            }
        };
        let view = account.view();
        self.state().replace_account(directory, account);
        view
    }

    pub fn account_state(&self) -> AccountState {
        self.state().account.view()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|_| panic!("Agent account state lock was poisoned"))
    }

    fn account_writer(&self) -> MutexGuard<'_, ()> {
        self.account_writer
            .lock()
            .unwrap_or_else(|_| panic!("Agent account writer lock was poisoned"))
    }
}

impl State {
    fn replace_account(&mut self, directory: Option<PathBuf>, account: Account) {
        self.revision = self
            .revision
            .checked_add(1)
            .unwrap_or_else(|| panic!("Agent account revision exhausted"));
        self.directory = directory;
        self.account = account;
        self.renewal = renewal::RenewalState::default();
    }
}

impl Account {
    fn view(&self) -> AccountState {
        match self {
            Account::SignedOut => AccountState::SignedOut,
            Account::SignedIn(credentials) => AccountState::SignedIn(credentials.summary().clone()),
            Account::Unavailable(reason) => AccountState::Unavailable(*reason),
        }
    }
}
