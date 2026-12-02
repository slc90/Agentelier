use crate::{
    models::ModelSelection,
    projects::ProjectId,
    record_files::{RecordFiles, now},
};
use serde::{Deserialize, Serialize};
use std::{cmp::Reverse, io, path::PathBuf};
pub use uuid::Uuid as SessionId;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Session {
    pub id: SessionId,
    pub project_id: Option<ProjectId>,
    pub directory: Option<PathBuf>,
    pub name: Option<SessionName>,
    pub selection: ModelSelection,
    pub turns: Vec<Turn>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<u64>,
    pub updated_at: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionName {
    pub text: String,
    pub source: NameSource,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum NameSource {
    Temporary,
    Manual,
    Model,
}

impl SessionName {
    fn temporary(user: &str) -> Self {
        const TITLE_CHARACTERS: usize = 40;
        Self {
            text: user
                .trim()
                .chars()
                .take(TITLE_CHARACTERS)
                .map(|c| if c.is_whitespace() { ' ' } else { c })
                .collect(),
            source: NameSource::Temporary,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(from = "StoredTurn")]
pub struct Turn {
    pub user: String,
    pub assistant: String,
    pub status: ReplyStatus,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub enum ReplyStatus {
    Pending,
    Completed,
    Failed(String),
    Stopped,
    Interrupted,
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum StoredTurn {
    Current {
        user: String,
        assistant: String,
        status: ReplyStatus,
    },
    Legacy {
        user: String,
        reply: Option<Result<String, String>>,
    },
}

impl From<StoredTurn> for Turn {
    fn from(stored: StoredTurn) -> Self {
        match stored {
            StoredTurn::Current {
                user,
                assistant,
                status,
            } => Self {
                user,
                assistant,
                status,
            },
            StoredTurn::Legacy { user, reply } => match reply {
                Some(Ok(assistant)) => Self {
                    user,
                    assistant,
                    status: ReplyStatus::Completed,
                },
                Some(Err(reason)) => Self {
                    status: ReplyStatus::Failed(reason),
                    ..Self::pending(user)
                },
                None => Self::pending(user),
            },
        }
    }
}

impl Turn {
    fn pending(user: String) -> Self {
        Self {
            user,
            assistant: String::new(),
            status: ReplyStatus::Pending,
        }
    }
}

impl Session {
    pub fn interrupt_pending(&mut self, active_turn: Option<usize>) -> bool {
        let mut changed = false;
        for (index, turn) in self.turns.iter_mut().enumerate() {
            if turn.status == ReplyStatus::Pending && Some(index) != active_turn {
                turn.status = ReplyStatus::Interrupted;
                changed = true;
            }
        }
        changed
    }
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
        entries.sort_unstable_by_key(SessionSummary::newest_first);
        Ok(entries)
    }

    pub fn accept_first(
        &self,
        project_id: Option<ProjectId>,
        directory: Option<PathBuf>,
        selection: ModelSelection,
        user: String,
    ) -> io::Result<Session> {
        if let Some(path) = &directory {
            crate::projects::ProjectStore::check_directory(path).map_err(|reason| {
                io::Error::new(
                    reason.kind(),
                    format!("工作目录不可用，请重新选择或清除：{reason}"),
                )
            })?;
        }
        let accepted_at = now();
        let session = Session {
            id: SessionId::new_v4(),
            project_id,
            directory,
            selection,
            name: Some(SessionName::temporary(&user)),
            turns: vec![Turn::pending(user)],
            created_at: Some(accepted_at),
            updated_at: accepted_at,
        };
        self.files.create(session.id, &session)?;
        Ok(session)
    }

    pub fn accept_next(&self, id: SessionId, user: String) -> io::Result<Session> {
        let mut next = self.load(id)?;
        next.interrupt_pending(None);
        next.turns.push(Turn::pending(user));
        next.updated_at = now();
        self.save(&next)?;
        Ok(next)
    }

    pub fn rename(&self, id: SessionId, name: &str) -> io::Result<Session> {
        if name.trim().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "会话名称不能为空",
            ));
        }
        let mut session = self.load(id)?;
        session.name = Some(SessionName {
            text: name.to_owned(),
            source: NameSource::Manual,
        });
        self.save(&session)?;
        Ok(session)
    }

    pub fn apply_model_name(&self, id: SessionId, candidate: &str) -> io::Result<Option<Session>> {
        let mut session = match self.load(id) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            result => result?,
        };
        if session
            .name
            .as_ref()
            .is_some_and(|name| name.source != NameSource::Temporary)
        {
            return Ok(None);
        }
        session.name = Some(SessionName {
            text: candidate.to_owned(),
            source: NameSource::Model,
        });
        self.save(&session)?;
        Ok(Some(session))
    }

    pub fn save(&self, session: &Session) -> io::Result<()> {
        self.files.replace(session.id, session)
    }
}

pub struct SessionSummary {
    pub id: SessionId,
    pub project_id: Option<ProjectId>,
    pub title: String,
    pub name_source: NameSource,
    pub updated_at: u64,
}

impl SessionSummary {
    pub fn newest_first(&self) -> Reverse<(u64, SessionId)> {
        Reverse((self.updated_at, self.id))
    }
}

impl From<&Session> for SessionSummary {
    fn from(session: &Session) -> Self {
        let name = session.name.clone().unwrap_or_else(|| {
            let first = session
                .turns
                .first()
                .unwrap_or_else(|| panic!("Session {} has no turns", session.id));
            SessionName::temporary(&first.user)
        });
        Self {
            id: session.id,
            project_id: session.project_id,
            title: name.text,
            name_source: name.source,
            updated_at: session.updated_at,
        }
    }
}
