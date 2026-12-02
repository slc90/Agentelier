use crate::{
    models::ModelSelection,
    projects::ProjectId,
    record_files::{RecordFiles, now},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
};
pub use uuid::Uuid as SessionId;

mod journal;
mod removal;
mod summary;
use journal::Entry;
pub use summary::SessionSummary;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Session {
    pub id: SessionId,
    pub project_id: Option<ProjectId>,
    pub directory: Option<PathBuf>,
    pub name: Option<SessionName>,
    #[serde(default)]
    pub archived: bool,
    pub selection: ModelSelection,
    pub turns: Vec<Arc<Turn>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<u64>,
    pub updated_at: u64,
    #[serde(skip)]
    log_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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

pub struct SessionStore {
    files: RecordFiles,
    // Serialize storage operations and retain the intended turn across an uncertain append.
    unconfirmed_users: Mutex<HashMap<SessionId, usize>>,
}

pub struct SessionListing {
    pub entries: Vec<SessionSummary>,
    pub errors: Vec<String>,
}

impl SessionStore {
    pub fn new(directory: PathBuf) -> Self {
        Self {
            files: RecordFiles(directory),
            unconfirmed_users: Mutex::default(),
        }
    }

    pub fn load(&self, id: SessionId) -> io::Result<Session> {
        let _guard = self.lock();
        self.load_unlocked(id)
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<SessionId, usize>> {
        self.unconfirmed_users
            .lock()
            .unwrap_or_else(|_| panic!("Session store lock was poisoned"))
    }

    fn load_unlocked(&self, id: SessionId) -> io::Result<Session> {
        removal::recover(self, id)?;
        let mut session: Session = self.files.read(id)?;
        if session.id != id || session.turns.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("无效的会话记录 {id}"),
            ));
        }
        self.replay_log(&mut session)?;
        Ok(session)
    }

    pub fn summaries(&self) -> io::Result<SessionListing> {
        let _guard = self.lock();
        let mut failures = removal::recover_all(self)?;
        let mut entries = Vec::new();
        for id in self.files.ids()? {
            if let std::collections::hash_map::Entry::Vacant(slot) = failures.entry(id) {
                match self.read_summary(id) {
                    Ok(summary) => entries.push(summary),
                    Err(reason) => {
                        slot.insert(reason);
                    }
                }
            }
        }
        entries.sort_unstable_by_key(SessionSummary::newest_first);
        let errors = failures
            .into_iter()
            .map(|(id, reason)| format!("{id}：{reason}"))
            .collect();
        Ok(SessionListing { entries, errors })
    }

    pub fn delete(&self, id: SessionId) -> io::Result<()> {
        let mut pending = self.lock();
        let result = removal::delete(self, id);
        if result.is_ok() || matches!(self.files.path(id).try_exists(), Ok(false)) {
            pending.remove(&id);
        }
        result
    }

    pub fn contains(&self, id: SessionId) -> io::Result<bool> {
        let _guard = self.lock();
        self.files.path(id).try_exists()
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
            archived: false,
            turns: vec![Arc::new(Turn::pending(user))],
            created_at: Some(accepted_at),
            updated_at: accepted_at,
            log_bytes: 0,
        };
        let _guard = self.lock();
        self.files.create(session.id, &session)?;
        self.publish_summary(&session);
        Ok(session)
    }

    pub fn accept_next(&self, session: &mut Session, user: String) -> io::Result<()> {
        let mut pending = self.lock();
        let turn = pending
            .get(&session.id)
            .copied()
            .unwrap_or(session.turns.len());
        self.interrupt_unlocked(session, Some(turn))?;
        let result = self.commit_entry(
            session,
            Entry::User {
                turn,
                user,
                updated_at: now(),
            },
        );
        if result.is_ok() {
            pending.remove(&session.id);
        } else {
            pending.insert(session.id, turn);
        }
        result
    }

    pub fn finish_turn(
        &self,
        session: &mut Session,
        turn: usize,
        assistant: &str,
        status: &ReplyStatus,
    ) -> io::Result<()> {
        let _guard = self.lock();
        self.commit_entry(
            session,
            Entry::Finished {
                turn,
                assistant: assistant.to_owned(),
                status: status.clone(),
            },
        )
    }

    pub fn interrupt_pending(
        &self,
        session: &mut Session,
        active_turn: Option<usize>,
    ) -> io::Result<()> {
        let pending = self.lock();
        self.interrupt_unlocked(
            session,
            active_turn.or_else(|| pending.get(&session.id).copied()),
        )
    }

    fn interrupt_unlocked(
        &self,
        session: &mut Session,
        active_turn: Option<usize>,
    ) -> io::Result<()> {
        for index in 0..session.turns.len() {
            let turn = &session.turns[index];
            if Some(index) != active_turn && turn.status == ReplyStatus::Pending {
                let entry = Entry::Finished {
                    turn: index,
                    assistant: turn.assistant.clone(),
                    status: ReplyStatus::Interrupted,
                };
                self.commit_entry(session, entry)?;
            }
        }
        Ok(())
    }

    pub fn rename(&self, id: SessionId, name: &str) -> io::Result<Session> {
        if name.trim().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "会话名称不能为空",
            ));
        }
        let _guard = self.lock();
        let mut session = self.load_unlocked(id)?;
        self.commit_entry(
            &mut session,
            Entry::Name {
                name: SessionName {
                    text: name.to_owned(),
                    source: NameSource::Manual,
                },
            },
        )?;
        Ok(session)
    }

    pub fn apply_model_name(&self, id: SessionId, candidate: &str) -> io::Result<Option<Session>> {
        let _guard = self.lock();
        let mut session = match self.load_unlocked(id) {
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
        self.commit_entry(
            &mut session,
            Entry::Name {
                name: SessionName {
                    text: candidate.to_owned(),
                    source: NameSource::Model,
                },
            },
        )?;
        Ok(Some(session))
    }

    pub fn set_archived(&self, id: SessionId, archived: bool) -> io::Result<Session> {
        let _guard = self.lock();
        let mut session = self.load_unlocked(id)?;
        self.commit_entry(&mut session, Entry::Archive { archived })?;
        Ok(session)
    }
}
