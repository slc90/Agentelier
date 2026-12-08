use super::{Session, SessionId, SessionName, SessionStore, TaskId, TurnId, journal::Entry};
use agentelier_agent_records::now;
use serde::{Deserialize, Serialize};
use std::{io, sync::Arc};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct DelegatedTask {
    pub id: TaskId,
    pub agent: SessionId,
    pub parent_turn: TurnId,
    pub name: String,
    pub instructions: String,
    pub status: DelegationStatus,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(tag = "state", content = "detail", rename_all = "snake_case")]
pub enum DelegationStatus {
    Running,
    Completed(String),
    Failed(String),
    Interrupted(String),
}

impl DelegationStatus {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Completed(_) => "completed",
            Self::Failed(_) => "failed",
            Self::Interrupted(_) => "interrupted",
        }
    }

    pub fn is_terminal(&self) -> bool {
        *self != Self::Running
    }
}

impl Session {
    pub fn delegated(&self, agent: SessionId, name: &str) -> Self {
        let timestamp = now();
        Self {
            id: agent,
            project_id: self.project_id,
            directory: self.directory.clone(),
            project_instructions: self.project_instructions.clone(),
            project_instructions_after_turns: 0,
            name: Some(SessionName::temporary(name)),
            archived: false,
            selection: self.selection.clone(),
            turns: Vec::new(),
            created_at: Some(timestamp),
            updated_at: timestamp,
            log_bytes: 0,
            send_restriction: None,
            tool_tasks: Arc::default(),
            tool_outputs: Arc::default(),
            delegations: Arc::default(),
        }
    }

    pub fn delegations(&self) -> &[DelegatedTask] {
        &self.delegations
    }
}

impl SessionStore {
    pub fn delegated_histories(&self, parent: SessionId) -> Self {
        Self::new(self.session_dir(parent).join("agents"))
    }

    pub fn register_delegation(
        &self,
        session: &mut Session,
        task: DelegatedTask,
    ) -> io::Result<()> {
        let _guard = self.lock();
        self.commit_entry(session, Entry::DelegationRegistered { task })
    }

    pub fn finish_delegation(
        &self,
        session: &mut Session,
        task: TaskId,
        status: DelegationStatus,
    ) -> io::Result<()> {
        let _guard = self.lock();
        self.commit_entry(session, Entry::DelegationFinished { task, status })
    }
}
