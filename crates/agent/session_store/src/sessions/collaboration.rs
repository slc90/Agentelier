use super::{
    HistoryMessage, MessageId, Session, SessionId, SessionName, SessionStore, TaskId, TurnId,
    journal::Entry,
};
use agentelier_agent_models::{ModelSelection, SubagentSelection};
use agentelier_agent_records::now;
use serde::{Deserialize, Serialize};
use std::{io, sync::Arc};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Collaborator {
    Main,
    Child(SessionId),
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct CollaborationInput {
    pub id: MessageId,
    pub sender: Collaborator,
    pub recipient: Collaborator,
    #[serde(flatten)]
    pub content: CollaborationContent,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum CollaborationContent {
    Message { text: String },
    TaskResult { result: DelegationResult },
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct DelegationResult {
    pub task_id: TaskId,
    pub parent_turn: TurnId,
    pub name: String,
    pub status: DelegationStatus,
}

impl CollaborationInput {
    pub(super) fn for_result(task: &DelegatedTask) -> Self {
        Self {
            id: task.id,
            sender: Collaborator::Child(task.agent),
            recipient: Collaborator::Main,
            content: CollaborationContent::TaskResult {
                result: DelegationResult {
                    task_id: task.id,
                    parent_turn: task.parent_turn,
                    name: task.name.clone(),
                    status: task.status.clone(),
                },
            },
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct InboxEntry {
    pub input: CollaborationInput,
    pub delivered: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct DelegatedTask {
    pub id: TaskId,
    pub agent: SessionId,
    pub parent_turn: TurnId,
    pub name: String,
    pub instructions: String,
    #[serde(default)]
    pub kind: DelegationKind,
    pub status: DelegationStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection: Option<ModelSelection>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DelegationKind {
    #[default]
    Initial,
    FollowUp,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(tag = "state", content = "detail", rename_all = "snake_case")]
pub enum DelegationStatus {
    Queued,
    Running,
    Completed(String),
    Failed(String),
    Interrupted(String),
}

impl DelegationStatus {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Completed(_) => "completed",
            Self::Failed(_) => "failed",
            Self::Interrupted(_) => "interrupted",
        }
    }

    pub fn is_terminal(&self) -> bool {
        !matches!(self, Self::Queued | Self::Running)
    }
}

impl Session {
    pub fn restore_delegated(&self, agent: SessionId) -> Self {
        let initial = self
            .delegations()
            .iter()
            .find(|task| task.agent == agent && task.kind == DelegationKind::Initial)
            .unwrap_or_else(|| panic!("Missing initial delegation for subagent {agent}"));
        self.delegated(initial)
    }

    fn delegated(&self, initial: &DelegatedTask) -> Self {
        let agent = initial.agent;
        let selection = initial
            .selection
            .clone()
            .unwrap_or_else(|| panic!("Missing initial model selection for subagent {agent}"));
        assert!(
            self.channel.supports(&selection),
            "Invalid delegated selection for {agent}"
        );
        let timestamp = now();
        Self {
            id: agent,
            project_id: self.project_id,
            directory: self.directory.clone(),
            project_instructions: self.project_instructions.clone(),
            project_instructions_after_turns: 0,
            name: Some(SessionName::temporary(&initial.name)),
            archived: false,
            channel: self.channel,
            selection,
            turns: Vec::new(),
            created_at: Some(timestamp),
            updated_at: timestamp,
            log_bytes: 0,
            send_restriction: None,
            tool_tasks: Arc::default(),
            tool_outputs: Arc::default(),
            artifacts: Arc::default(),
            reply_artifacts: Arc::default(),
            sliders: Arc::default(),
            delegations: Arc::default(),
            inbox: Arc::default(),
        }
    }

    pub fn delegations(&self) -> &[DelegatedTask] {
        &self.delegations
    }

    pub fn knows_collaborator(&self, agent: Collaborator) -> bool {
        match agent {
            Collaborator::Main => true,
            Collaborator::Child(agent) => self.delegations().iter().any(|task| task.agent == agent),
        }
    }

    pub fn pending_collaboration(
        &self,
        recipient: Collaborator,
    ) -> impl Iterator<Item = &CollaborationInput> {
        self.inbox
            .iter()
            .filter(move |entry| !entry.delivered && entry.input.recipient == recipient)
            .map(|entry| &entry.input)
    }

    pub(super) fn has_collaboration_input(&self, id: MessageId) -> bool {
        self.turns.iter().flat_map(|turn| &turn.messages).any(
            |message| matches!(message, HistoryMessage::Collaboration(input) if input.id == id),
        )
    }
}

impl SessionStore {
    pub fn set_subagent_selection(
        &self,
        id: SessionId,
        selection: SubagentSelection,
    ) -> io::Result<Session> {
        let _guard = self.lock();
        let mut session = self.load_unlocked(id)?;
        assert!(
            session.selection.can_edit_subagent(),
            "Session {id} does not support a separate subagent selection"
        );
        self.commit_entry(&mut session, Entry::SubagentSelectionChanged { selection })?;
        Ok(session)
    }

    pub fn register_subagent(
        &self,
        session: &mut Session,
        task: &mut DelegatedTask,
        select: impl FnOnce(&ModelSelection) -> Result<ModelSelection, String>,
    ) -> io::Result<Session> {
        let _guard = self.lock();
        self.replay_log(session)?;
        let selection = select(&session.selection)
            .map_err(|reason| io::Error::new(io::ErrorKind::InvalidInput, reason))?;
        task.selection = Some(selection);
        let child = session.delegated(task);
        self.commit_entry(session, Entry::DelegationRegistered { task: task.clone() })?;
        Ok(child)
    }

    pub fn start_delegation(&self, session: &mut Session, task: TaskId) -> io::Result<()> {
        let _guard = self.lock();
        self.commit_entry(session, Entry::DelegationStarted { task })
    }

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

    pub fn send_collaboration(
        &self,
        session: &mut Session,
        input: CollaborationInput,
    ) -> io::Result<()> {
        let _guard = self.lock();
        self.commit_entry(session, Entry::CollaborationSent { input })
    }

    pub fn accept_collaboration(
        &self,
        session: &mut Session,
        turn: TurnId,
        inputs: &[CollaborationInput],
    ) -> io::Result<bool> {
        let _guard = self.lock();
        let mut appended = false;
        for input in inputs {
            if !session.has_collaboration_input(input.id) {
                self.commit_entry(
                    session,
                    Entry::CollaborationAccepted {
                        turn,
                        input: input.clone(),
                    },
                )?;
                appended = true;
            }
        }
        Ok(appended)
    }

    pub fn mark_collaboration_delivered(
        &self,
        session: &mut Session,
        recipient: Collaborator,
        inputs: Vec<MessageId>,
    ) -> io::Result<()> {
        let _guard = self.lock();
        self.commit_entry(session, Entry::CollaborationDelivered { recipient, inputs })
    }
}
