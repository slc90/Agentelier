use agentelier_agent_account::AccountHandle;
use agentelier_agent_models::Model;
use reqwest::Client;
use std::{path::PathBuf, sync::Mutex};
use tokio::sync::OnceCell;

pub struct CodexClient {
    pub(crate) account: AccountHandle,
    api_directory: Mutex<Option<PathBuf>>,
    pub(crate) model_catalog: Mutex<Vec<Model>>,
    pub(crate) reply_http: OnceCell<Client>,
}

impl CodexClient {
    pub fn new(account: AccountHandle) -> Self {
        Self {
            account,
            api_directory: Mutex::default(),
            model_catalog: Mutex::default(),
            reply_http: OnceCell::new(),
        }
    }

    pub fn set_api_directory(&self, directory: Option<PathBuf>) {
        *self
            .api_directory
            .lock()
            .unwrap_or_else(|_| panic!("API directory lock was poisoned")) = directory;
    }

    pub fn api_directory(&self) -> Option<PathBuf> {
        self.api_directory
            .lock()
            .unwrap_or_else(|_| panic!("API directory lock was poisoned"))
            .clone()
    }
}
