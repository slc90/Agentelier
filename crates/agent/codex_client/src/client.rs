use agentelier_agent_account::AccountHandle;
use agentelier_agent_models::Model;
use reqwest::Client;
use std::{path::PathBuf, sync::Mutex};
use tokio::sync::OnceCell;

pub struct CodexClient {
    pub(crate) account: AccountHandle,
    pub(crate) sockets: crate::chat::socket::Pool,
    pub(crate) prefixes: crate::chat::prefix::History,
    api_directory: Mutex<Option<PathBuf>>,
    pub(crate) model_catalog: Mutex<Vec<Model>>,
    reply_http: OnceCell<Client>,
    decisions_http: OnceCell<Client>,
}

impl CodexClient {
    pub fn new(account: AccountHandle) -> Self {
        Self {
            account,
            sockets: crate::chat::socket::Pool::default(),
            prefixes: crate::chat::prefix::History::default(),
            api_directory: Mutex::default(),
            model_catalog: Mutex::default(),
            reply_http: OnceCell::new(),
            decisions_http: OnceCell::new(),
        }
    }

    pub fn forget_session(&self, id: &str) {
        self.sockets.forget(id);
        self.reset_prefix(id);
    }

    pub fn reset_prefix(&self, id: &str) {
        self.prefixes.forget(id);
    }

    pub async fn warm_chat_connection(&self) {
        if let Ok(client) = self.reply_client().await
            && let Ok(credential) = self.account.access_credential().await
        {
            self.sockets.warm(client, &credential).await;
        }
    }

    pub(crate) async fn reply_client(&self) -> Result<&Client, String> {
        self.reply_http
            .get_or_try_init(|| async { crate::service::reply_client() })
            .await
    }

    pub(crate) async fn decisions_client(&self) -> Result<&Client, String> {
        // A concurrent streaming reply can occupy the only warm HTTP/1.1 connection.
        self.decisions_http
            .get_or_try_init(|| async { crate::service::client() })
            .await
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
