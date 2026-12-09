use agentelier_bridge_connection::{ProjectStore, SessionStore};
use bevy::prelude::*;
use std::sync::Arc;

#[derive(Resource)]
pub struct Records {
    sessions: Arc<SessionStore>,
    projects: Arc<ProjectStore>,
}

impl Records {
    pub(crate) fn new(sessions: Arc<SessionStore>, projects: Arc<ProjectStore>) -> Self {
        Self { sessions, projects }
    }

    pub fn sessions(&self) -> &Arc<SessionStore> {
        &self.sessions
    }

    pub(crate) fn projects(&self) -> &ProjectStore {
        &self.projects
    }
}
