use agentelier_agent_records::{read_record, temporary_record};
use agentelier_agent_session_store::SavedTurnRange;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
    time::Duration,
};

pub(crate) const CHECK_INTERVAL: Duration = Duration::from_secs(5);
const WAIT_MILLIS: u64 = 30 * 60 * 1000;

#[derive(Clone, Default, Serialize, JsonSchema)]
pub struct MemoryScheduleStatus {
    pub pending_since: Option<u64>,
    pub eligible_at: Option<u64>,
    pub last_started_at: Option<u64>,
    pub waiting_for_chat: bool,
}

#[derive(Deserialize, Serialize)]
struct LastStart {
    started_at: u64,
}

#[derive(Default)]
struct State {
    status: MemoryScheduleStatus,
    probe_error: Option<String>,
}

pub(crate) struct MemorySchedule {
    file: PathBuf,
    state: Mutex<State>,
}

impl MemorySchedule {
    pub(crate) fn open(gpt_space: &Path) -> io::Result<Self> {
        let file = gpt_space.join("memory").join("last-start.json");
        let last_started_at = match read_record::<LastStart>(&file) {
            Ok(start) => Some(start.started_at),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        Ok(Self {
            file,
            state: Mutex::new(State {
                status: MemoryScheduleStatus {
                    last_started_at,
                    ..Default::default()
                },
                probe_error: None,
            }),
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|_| panic!("Memory scheduler state lock was poisoned"))
    }

    pub(crate) fn status(&self) -> MemoryScheduleStatus {
        self.lock().status.clone()
    }

    pub(crate) fn observe(&self, ranges: &[SavedTurnRange], at: u64) -> bool {
        let mut state = self.lock();
        if state.probe_error.take().is_some() {
            tracing::debug!("已恢复长期记忆待处理范围检查");
        }
        let status = &mut state.status;
        let pending_since = ranges
            .iter()
            .flat_map(|range| range.turns.iter().map(|turn| turn.ended_at))
            .min();
        let eligible_at = pending_since.map(|since| {
            since
                .max(status.last_started_at.unwrap_or(0))
                .saturating_add(WAIT_MILLIS)
        });
        if pending_since != status.pending_since {
            tracing::debug!(?pending_since, ?eligible_at, "长期记忆待处理范围已变化");
            status.pending_since = pending_since;
        }
        status.eligible_at = eligible_at;
        let ready = eligible_at.is_some_and(|deadline| at >= deadline);
        if !ready {
            status.waiting_for_chat = false;
        }
        ready
    }

    pub(crate) fn waiting_for_chat(&self) {
        let mut state = self.lock();
        if !state.status.waiting_for_chat {
            state.status.waiting_for_chat = true;
            tracing::debug!("长期记忆整理等待普通聊天轮次结束");
        }
    }

    pub(crate) fn record_start(&self, started_at: u64) -> io::Result<()> {
        let directory = self
            .file
            .parent()
            .unwrap_or_else(|| panic!("Memory scheduler file must have a parent"));
        fs::create_dir_all(directory)?;
        temporary_record(directory, &LastStart { started_at })?.persist(&self.file)?;
        let mut state = self.lock();
        state.status.last_started_at = Some(started_at);
        state.status.waiting_for_chat = false;
        tracing::info!(started_at, "已启动一批长期记忆整理");
        Ok(())
    }

    pub(crate) fn scan_failed(&self, error: String) {
        let mut state = self.lock();
        if state.probe_error.as_ref() != Some(&error) {
            tracing::error!(%error, "无法读取长期记忆的待处理范围");
            state.probe_error = Some(error);
        }
    }
}
