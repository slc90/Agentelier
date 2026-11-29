use crate::codex_oauth::{
    CodexAccountSummary, CodexCredentials, CredentialStore, CredentialStoreError,
};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
};
use tracing::info;

mod login;
pub use login::{LoginAttempt, LoginError};

#[derive(Clone, PartialEq, Eq)]
pub enum AccountState {
    SignedOut,
    SignedIn(CodexAccountSummary),
    Unavailable(CredentialStoreError),
}

#[derive(Default)]
enum Account {
    #[default]
    SignedOut,
    SignedIn(CodexCredentials),
    Unavailable(CredentialStoreError),
}

#[derive(Default)]
struct State {
    account: Account,
    directory: Option<PathBuf>,
    login: Option<login::ActiveLogin>,
}

#[derive(Clone, Default)]
pub struct Agent {
    state: Arc<Mutex<State>>,
}

impl Agent {
    pub fn restore(&self, directory: Option<PathBuf>) -> AccountState {
        let mut state = self.state();
        state.directory = directory;
        let credentials = match &state.directory {
            Some(directory) => CredentialStore::new(directory.clone()).load(),
            None => Ok(None),
        };
        state.account = match credentials {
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
                Account::Unavailable(reason)
            }
        };
        state.account.view()
    }

    pub fn account_state(&self) -> AccountState {
        self.state().account.view()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|_| panic!("Agent account state lock was poisoned"))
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
