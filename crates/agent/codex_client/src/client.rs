use crate::ApiConfig;
use agentelier_agent_account::AccountHandle;
use agentelier_agent_models::Model;
use reqwest::Client;
use std::sync::{Arc, Mutex};
use tokio::sync::OnceCell;

pub struct CodexClient {
    pub(crate) account: AccountHandle,
    pub(crate) api_config: Arc<ApiConfig>,
    pub(crate) model_catalog: Mutex<Vec<Model>>,
    pub(crate) reply_http: OnceCell<Client>,
}

impl CodexClient {
    pub fn new(account: AccountHandle, api_config: Arc<ApiConfig>) -> Self {
        Self {
            account,
            api_config,
            model_catalog: Mutex::default(),
            reply_http: OnceCell::new(),
        }
    }
}
