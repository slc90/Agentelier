use super::Shared;
use crate::memory::{Memory, consolidation, observation};
use agentelier_agent_account::AccountState;
use agentelier_agent_session_store::{SavedTurnRange, SessionStore};
use std::sync::Arc;
use tokio::task::JoinSet;

pub(super) fn start_extraction(tasks: &mut JoinSet<()>, shared: Arc<Shared>, started_at: u64) {
    tasks.spawn_local(async move {
        let memory = Arc::clone(&shared.memory);
        let store = Arc::clone(&shared.store);
        let result = tokio::select! {
            biased;
            () = shared.shutdown.cancelled() => {
                shared.memory_jobs.cancel(started_at);
                return;
            }
            result = async {
                let ranges = scan(memory, store).await?;
                observation::extract(&shared.client, &ranges).await
            } => result,
        };
        if let Err(error) = &result {
            tracing::error!(%error, "协作观察提取失败");
        }
        shared.memory_jobs.finish_extraction(started_at, result);
    });
}

async fn scan(
    memory: Arc<Memory>,
    store: Arc<SessionStore>,
) -> Result<Vec<SavedTurnRange>, String> {
    tokio::task::spawn_blocking(move || memory.scan(&store))
        .await
        .unwrap_or_else(|error| panic!("Memory scan task failed: {error}"))
        .map_err(|error| error.to_string())
}

pub(super) fn start_batch(
    tasks: &mut JoinSet<()>,
    shared: Arc<Shared>,
    started_at: u64,
    ranges: Option<Vec<SavedTurnRange>>,
) {
    if let Err(error) = shared.memory_schedule.record_start(started_at) {
        tracing::error!(%error, "无法保存长期记忆批次的启动时间");
        shared
            .memory_jobs
            .finish_consolidation(started_at, Err(error.to_string()));
        return;
    }
    tasks.spawn_local(async move {
        let result = tokio::select! {
            biased;
            () = shared.shutdown.cancelled() => {
                shared.memory_jobs.cancel(started_at);
                return;
            }
            result = async {
                let ranges = match ranges {
                    Some(ranges) => ranges,
                    None => scan(Arc::clone(&shared.memory), Arc::clone(&shared.store)).await?,
                };
                consolidation::process(&shared.memory, &shared.store, &shared.client, &ranges).await
            } => result,
        };
        if let Err(error) = &result {
            tracing::error!(%error, "本批长期记忆整理失败");
        }
        shared.memory_jobs.finish_consolidation(started_at, result);
    });
}

pub(super) async fn schedule(shared: &Arc<Shared>, tasks: &mut JoinSet<()>) {
    if shared.memory_jobs.running() {
        return;
    }
    let ranges = match scan(Arc::clone(&shared.memory), Arc::clone(&shared.store)).await {
        Ok(ranges) => ranges,
        Err(error) => {
            shared.memory_schedule.scan_failed(error);
            return;
        }
    };
    if !shared
        .memory_schedule
        .observe(&ranges, agentelier_agent_records::now())
        || shared.shutdown.is_cancelled()
        || !matches!(shared.account.account_state(), AccountState::SignedIn(_))
    {
        return;
    }
    if shared
        .sessions
        .while_idle(|| {
            if let Some(started_at) = shared.memory_jobs.begin_consolidation() {
                start_batch(tasks, Arc::clone(shared), started_at, Some(ranges));
            }
        })
        .is_none()
    {
        shared.memory_schedule.waiting_for_chat();
    }
}
