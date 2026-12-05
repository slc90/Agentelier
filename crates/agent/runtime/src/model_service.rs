use agentelier_agent_account::AccountHandle;
use agentelier_agent_models::Model;
use std::sync::Mutex;

pub(crate) struct ModelService {
    pub(crate) account: AccountHandle,
    pub(crate) model_catalog: Mutex<Vec<Model>>,
}

impl ModelService {
    pub(crate) fn new(account: AccountHandle) -> Self {
        Self {
            account,
            model_catalog: Mutex::default(),
        }
    }
}
