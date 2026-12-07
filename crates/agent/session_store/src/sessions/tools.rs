use super::{Entry, Session, SessionId, SessionStore, TurnId};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io, path::PathBuf, sync::Arc};
use uuid::Uuid;

pub type TaskId = Uuid;
pub type ExecutionId = Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct TaskOrigin {
    pub session: SessionId,
    pub turn: TurnId,
    pub task: TaskId,
    pub execution: ExecutionId,
    pub call_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskExecution {
    Registered,
    WaitingForPermit,
    Running,
    Cancelling,
    Succeeded,
    Failed,
    TimedOut,
    Cancelled,
    NotExecuted,
    Unconfirmed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskResources {
    None,
    Held,
    Releasing,
    ReleaseUnconfirmed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResultPersistence {
    Pending,
    Committed,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestDelivery {
    Pending,
    Included,
    Succeeded,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct ToolTask {
    pub origin: TaskOrigin,
    pub directory: Option<PathBuf>,
    pub execution: TaskExecution,
    pub resources: TaskResources,
    pub persistence: ResultPersistence,
    pub output_id: Option<Uuid>,
    pub delivery: RequestDelivery,
}

impl ToolTask {
    pub fn register(origin: TaskOrigin, directory: Option<PathBuf>) -> Self {
        Self {
            origin,
            directory,
            execution: TaskExecution::Registered,
            resources: TaskResources::None,
            persistence: ResultPersistence::Pending,
            output_id: None,
            delivery: RequestDelivery::Pending,
        }
    }
}

impl Session {
    pub fn tool_tasks(&self) -> &BTreeMap<TaskId, ToolTask> {
        &self.tool_tasks
    }

    pub(super) fn check_tool_registration(&self, task: &ToolTask) -> io::Result<bool> {
        let origin = &task.origin;
        if self.tool_tasks.get(&origin.task) == Some(task) {
            return Ok(false);
        }
        let has_call = self.turns.iter().any(|turn| {
            turn.id == origin.turn
                && turn.messages.iter().any(|message| match message {
                    super::HistoryMessage::Assistant(reply) => {
                        matches!(reply.result, super::ResponseResult::Completed(_))
                            && reply.context_items().iter().any(|item| {
                                item["type"] == "function_call"
                                    && item["call_id"].as_str() == Some(&origin.call_id)
                            })
                    }
                    super::HistoryMessage::User(_) => false,
                })
        });
        if origin.session != self.id
            || origin.call_id.is_empty()
            || !has_call
            || self.tool_tasks.contains_key(&origin.task)
            || self.tool_tasks.values().any(|existing| {
                existing.origin.call_id == origin.call_id
                    || existing.origin.execution == origin.execution
            })
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("会话 {} 的工具调用 {} 登记无效", self.id, origin.call_id),
            ));
        }
        Ok(true)
    }

    pub(super) fn apply_tool_registration(&mut self, task: ToolTask) {
        Arc::make_mut(&mut self.tool_tasks).insert(task.origin.task, task);
    }
}

impl SessionStore {
    pub fn record_tool_task(&self, session: &mut Session, task: ToolTask) -> io::Result<()> {
        let _guard = self.lock();
        self.commit_entry(session, Entry::ToolTaskRegistered { task })
    }
}
