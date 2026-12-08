use super::{consolidation::MemoryBatchResult, observation::MemoryObservation};
use agentelier_agent_records::now;
use schemars::JsonSchema;
use serde::Serialize;
use std::sync::{Mutex, MutexGuard};

#[derive(Clone, Default, JsonSchema, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum MemoryJobState {
    #[default]
    Idle,
    Extracting {
        started_at: u64,
    },
    Extracted {
        started_at: u64,
        finished_at: u64,
        observations: Vec<MemoryObservation>,
    },
    Consolidating {
        started_at: u64,
    },
    Consolidated {
        started_at: u64,
        finished_at: u64,
        batch: MemoryBatchResult,
    },
    Failed {
        started_at: u64,
        finished_at: u64,
        reason: String,
    },
    Cancelled {
        started_at: u64,
        finished_at: u64,
    },
}

#[derive(Default)]
pub(crate) struct MemoryJobs(Mutex<MemoryJobState>);

impl MemoryJobs {
    fn lock(&self) -> MutexGuard<'_, MemoryJobState> {
        self.0
            .lock()
            .unwrap_or_else(|_| panic!("Background memory job state lock was poisoned"))
    }

    pub(crate) fn begin_extraction(&self) -> Option<u64> {
        let mut state = self.lock();
        if state.running() {
            return None;
        }
        let started_at = now();
        *state = MemoryJobState::Extracting { started_at };
        Some(started_at)
    }

    pub(crate) fn begin_consolidation(&self) -> Option<u64> {
        let mut state = self.lock();
        if state.running() {
            return None;
        }
        let started_at = now();
        *state = MemoryJobState::Consolidating { started_at };
        Some(started_at)
    }

    pub(crate) fn finish_consolidation(
        &self,
        started_at: u64,
        result: Result<MemoryBatchResult, String>,
    ) {
        let finished_at = now();
        *self.lock() = match result {
            Ok(batch) => MemoryJobState::Consolidated {
                started_at,
                finished_at,
                batch,
            },
            Err(reason) => MemoryJobState::Failed {
                started_at,
                finished_at,
                reason,
            },
        };
    }

    pub(crate) fn finish_extraction(
        &self,
        started_at: u64,
        result: Result<Vec<MemoryObservation>, String>,
    ) {
        let finished_at = now();
        *self.lock() = match result {
            Ok(observations) => MemoryJobState::Extracted {
                started_at,
                finished_at,
                observations,
            },
            Err(reason) => MemoryJobState::Failed {
                started_at,
                finished_at,
                reason,
            },
        };
    }

    pub(crate) fn state(&self) -> MemoryJobState {
        self.lock().clone()
    }

    pub(crate) fn running(&self) -> bool {
        self.lock().running()
    }

    pub(crate) fn cancel(&self, started_at: u64) {
        *self.lock() = MemoryJobState::Cancelled {
            started_at,
            finished_at: now(),
        };
        tracing::debug!(started_at, "应用关闭，已取消长期记忆后台任务");
    }
}

impl MemoryJobState {
    pub(crate) fn running(&self) -> bool {
        matches!(self, Self::Extracting { .. } | Self::Consolidating { .. })
    }
}
