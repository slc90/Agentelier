use agentelier_bridge_connection::{ProjectStore, SessionStore};
use bevy::prelude::*;
use std::{path::Path, sync::Arc};

#[derive(Resource)]
pub struct Records {
    sessions: Arc<SessionStore>,
    projects: ProjectStore,
}

impl Records {
    pub(crate) fn new(root: &Path) -> Self {
        Self {
            sessions: Arc::new(SessionStore::new(root.join("sessions"))),
            projects: ProjectStore::new(root.join("projects")),
        }
    }

    pub fn sessions(&self) -> &Arc<SessionStore> {
        &self.sessions
    }

    pub(crate) fn projects(&self) -> &ProjectStore {
        &self.projects
    }
}
