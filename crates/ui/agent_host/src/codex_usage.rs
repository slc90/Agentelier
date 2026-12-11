use crate::AgentHost;
use agentelier_bridge_connection::{AccountState, CodexUsage, SubmitError};
use bevy::prelude::Resource;

#[derive(Resource, Default)]
pub struct CodexUsageCache {
    account: Option<AccountState>,
    snapshot: Option<CodexUsage>,
    refresh: Option<Refresh>,
}

struct Refresh {
    operation_id: u64,
    pending: bool,
}

impl CodexUsageCache {
    pub fn snapshot(&self) -> Option<CodexUsage> {
        self.snapshot
    }

    pub fn is_refreshing(&self) -> bool {
        self.refresh.as_ref().is_some_and(|refresh| refresh.pending)
    }

    pub fn refresh(&mut self, host: &AgentHost) {
        if !matches!(self.account, Some(AccountState::SignedIn(_))) || self.is_refreshing() {
            return;
        }
        match host.load_codex_usage() {
            Ok(operation_id) => {
                self.refresh = Some(Refresh {
                    operation_id,
                    pending: true,
                });
            }
            Err(SubmitError::Closed) => {}
            Err(error) => panic!("Cannot submit Codex usage query: {error}"),
        }
    }

    pub(crate) fn account_changed(&mut self, account: &AccountState, host: &AgentHost) {
        if self.account.as_ref() != Some(account) {
            self.account = Some(account.clone());
            self.snapshot = None;
            self.refresh = None;
            self.refresh(host);
        }
    }

    pub(crate) fn complete(&mut self, operation_id: u64, usage: Option<CodexUsage>) {
        if let Some(refresh) = &mut self.refresh
            && refresh.pending
            && refresh.operation_id == operation_id
        {
            refresh.pending = false;
            if let Some(usage) = usage {
                self.snapshot = Some(usage);
            }
        }
    }

    #[cfg(feature = "brp")]
    pub fn query_info(&self) -> (Option<u64>, bool) {
        self.refresh.as_ref().map_or((None, false), |refresh| {
            (Some(refresh.operation_id), refresh.pending)
        })
    }
}
