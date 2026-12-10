use agentelier_agent_account::AccountHandle;
use agentelier_agent_models::Model;
use reqwest::Client;
use std::sync::Mutex;
use tokio::sync::OnceCell;

pub struct CodexClient {
    pub(crate) account: AccountHandle,
    pub(crate) model_catalog: Mutex<Vec<Model>>,
    pub(crate) reply_http: OnceCell<Client>,
}

impl CodexClient {
    pub fn new(account: AccountHandle) -> Self {
        Self {
            account,
            model_catalog: Mutex::default(),
            reply_http: OnceCell::new(),
        }
    }
}
