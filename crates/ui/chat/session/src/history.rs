use crate::Records;
use agentelier_bridge_connection::{ProjectId, SessionId, SessionSummary};
use agentelier_ui_chat_activity::Unread;
use bevy::prelude::*;

#[derive(Default, Resource)]
pub struct History {
    entries: Vec<SessionSummary>,
    load_error: Option<String>,
}

impl History {
    pub fn entries(&self) -> &[SessionSummary] {
        &self.entries
    }

    pub fn load_error(&self) -> Option<&str> {
        self.load_error.as_deref()
    }

    pub fn remove(&mut self, id: SessionId) {
        self.entries.retain(|entry| entry.id != id);
    }

    pub fn visible_in(
        &self,
        project_id: Option<ProjectId>,
    ) -> impl Iterator<Item = &SessionSummary> {
        self.entries
            .iter()
            .filter(move |entry| !entry.archived && entry.project_id == project_id)
    }

    pub fn project_unread(&self, id: ProjectId, unread: &Unread) -> bool {
        self.visible_in(Some(id))
            .any(|entry| unread.contains(entry.id))
    }

    pub fn record(&mut self, entry: SessionSummary) {
        self.entries.retain(|other| other.id != entry.id);
        let position = self
            .entries
            .partition_point(|other| other.newest_first() < entry.newest_first());
        self.entries.insert(position, entry);
    }
}

pub(crate) fn load(records: Res<Records>, mut history: ResMut<History>) {
    match records.sessions().summaries() {
        Ok(listing) => {
            history.entries = listing.entries;
            if !listing.errors.is_empty() {
                history.load_error =
                    Some(format!("部分会话无法恢复：{}", listing.errors.join("\n")));
            }
        }
        Err(error) => history.load_error = Some(format!("无法读取会话摘要：{error}")),
    }
}
