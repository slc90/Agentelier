pub use agentelier_bridge_connection::{ProjectId, SessionId};
use bevy::prelude::{Entity, Message};

#[derive(Message)]
pub struct ArchiveQuery(pub Entity);

#[derive(Clone, Copy)]
pub enum ArchiveAction {
    Unarchive,
    Delete,
}

#[derive(Message)]
pub struct ArchiveRequest {
    pub window: Entity,
    pub id: SessionId,
    pub action: ArchiveAction,
}

#[derive(Message)]
pub struct ArchiveResult {
    pub window: Entity,
    pub id: SessionId,
    pub result: Result<(), String>,
}

#[derive(Clone, Message)]
pub struct ArchiveList {
    pub window: Entity,
    pub projects: Vec<ArchiveProject>,
    pub sessions: Vec<ArchivedSession>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ArchiveProject {
    pub id: ProjectId,
    pub name: String,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ArchivedSession {
    pub id: SessionId,
    pub project_id: Option<ProjectId>,
    pub title: String,
    pub updated_at: u64,
}
