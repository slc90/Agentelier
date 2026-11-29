use crate::codex_oauth::{
    CodexAccountSummary, CodexCredentials, CredentialStore, CredentialStoreError,
};
use std::path::PathBuf;
use tracing::info;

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
pub struct Agent {
    account: Account,
    directory: Option<PathBuf>,
}

impl Agent {
    pub fn restore(&mut self, directory: Option<PathBuf>) -> AccountState {
        self.directory = directory;
        let credentials = match &self.directory {
            Some(directory) => CredentialStore::new(directory.clone()).load(),
            None => Ok(None),
        };
        self.account = match credentials {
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
        self.account_state()
    }

    pub fn account_state(&self) -> AccountState {
        match &self.account {
            Account::SignedOut => AccountState::SignedOut,
            Account::SignedIn(credentials) => AccountState::SignedIn(credentials.summary().clone()),
            Account::Unavailable(reason) => AccountState::Unavailable(*reason),
        }
    }
}
