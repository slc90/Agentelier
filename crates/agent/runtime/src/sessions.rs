use crate::{
    models::ModelSelection,
    record_files::{RecordFiles, now},
};
use serde::{Deserialize, Serialize};
use std::{io, path::PathBuf};
pub use uuid::Uuid as SessionId;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Session {
    pub id: SessionId,
    pub selection: ModelSelection,
    pub turns: Vec<Turn>,
    pub updated_at: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Turn {
    pub user: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<Result<String, String>>,
}

pub struct SessionStore {
    files: RecordFiles,
}

impl SessionStore {
    pub fn new(directory: PathBuf) -> Self {
        Self {
            files: RecordFiles(directory),
        }
    }

    pub fn load(&self, id: SessionId) -> io::Result<Session> {
        let session: Session = self.files.read(id)?;
        if session.id != id || session.turns.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("无效的会话记录 {id}"),
            ));
        }
        Ok(session)
    }

    pub fn recent(&self) -> io::Result<Vec<SessionSummary>> {
        let mut entries = Vec::new();
        for id in self.files.ids()? {
            entries.push(SessionSummary::from(&self.load(id)?));
        }
        entries.sort_by_key(|item| std::cmp::Reverse((item.updated_at, item.id)));
        Ok(entries)
    }

    pub fn accept_first(&self, selection: ModelSelection, user: String) -> io::Result<Session> {
        let session = Session {
            id: SessionId::new_v4(),
            selection,
            turns: vec![Turn { user, reply: None }],
            updated_at: now(),
        };
        self.files.create(session.id, &session)?;
        Ok(session)
    }

    pub fn accept_next(&self, current: &Session, user: String) -> io::Result<Session> {
        let mut next = current.clone();
        next.turns.push(Turn { user, reply: None });
        next.updated_at = now();
        self.save(&next)?;
        Ok(next)
    }

    pub fn save(&self, session: &Session) -> io::Result<()> {
        self.files.replace(session.id, session)
    }
}

pub struct SessionSummary {
    pub id: SessionId,
    pub title: String,
    pub updated_at: u64,
}

impl From<&Session> for SessionSummary {
    fn from(session: &Session) -> Self {
        let first = session
            .turns
            .first()
            .unwrap_or_else(|| panic!("Session {} has no turns", session.id));
        let title = first
            .user
            .trim()
            .chars()
            .take(40)
            .map(|c| if c.is_whitespace() { ' ' } else { c })
            .collect();
        Self {
            id: session.id,
            title,
            updated_at: session.updated_at,
        }
    }
}
