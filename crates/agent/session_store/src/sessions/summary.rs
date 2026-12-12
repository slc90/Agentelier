use super::{NameSource, ReplyStatus, Session, SessionId, SessionName, SessionStore};
use agentelier_agent_projects::ProjectId;
use agentelier_agent_records::temporary_record;
use serde::{Deserialize, Serialize};
use std::{
    cmp::Reverse,
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Deserialize, Serialize, PartialEq, Eq)]
pub struct SessionSummary {
    pub id: SessionId,
    pub project_id: Option<ProjectId>,
    pub title: String,
    pub name_source: NameSource,
    pub archived: bool,
    pub updated_at: u64,
    #[serde(default)]
    pub failed: bool,
}

const SUMMARY_VERSION: u32 = 1;

#[derive(Deserialize, Serialize, PartialEq, Eq)]
struct FileRevision {
    bytes: u64,
    modified: SystemTime,
}

impl FileRevision {
    fn read(path: &Path) -> io::Result<Self> {
        let metadata = fs::metadata(path)?;
        Ok(Self {
            bytes: metadata.len(),
            modified: metadata.modified()?,
        })
    }
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
struct RecordRevision {
    base: FileRevision,
    journal: Option<FileRevision>,
}

#[derive(Deserialize, Serialize)]
struct StoredSummary {
    #[serde(default)]
    version: u32,
    revision: RecordRevision,
    summary: SessionSummary,
}

impl SessionStore {
    fn summary_path(&self, id: SessionId) -> PathBuf {
        self.session_dir(id).join("summary.json")
    }

    fn revision(&self, id: SessionId) -> io::Result<RecordRevision> {
        let base = FileRevision::read(&self.base_path(id))?;
        let journal = match FileRevision::read(&self.log_path(id)) {
            Ok(revision) => Some(revision),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        Ok(RecordRevision { base, journal })
    }

    pub(super) fn read_summary(&self, id: SessionId) -> io::Result<SessionSummary> {
        let revision = self.revision(id)?;
        let cached = fs::read(self.summary_path(id)).and_then(|data| {
            serde_json::from_slice::<StoredSummary>(&data).map_err(io::Error::from)
        });
        match cached {
            Ok(cached)
                if cached.version == SUMMARY_VERSION
                    && cached.summary.id == id
                    && cached.revision == revision =>
            {
                return Ok(cached.summary);
            }
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                tracing::warn!(session = %id, error = %error, "无法读取会话摘要，将从会话记录重建");
            }
            _ => {}
        }
        let summary = SessionSummary::from(&self.load_history(id)?);
        Ok(self.store_summary(summary, revision))
    }

    pub(super) fn publish_summary(&self, session: &Session) {
        match self.revision(session.id) {
            Ok(revision)
                if revision.journal.as_ref().map_or(0, |file| file.bytes) == session.log_bytes =>
            {
                self.store_summary(session.into(), revision);
            }
            Ok(_) => {}
            Err(error) => {
                tracing::error!(session = %session.id, error = %error, "无法取得已保存会话的摘要位置");
            }
        }
    }

    fn store_summary(&self, summary: SessionSummary, revision: RecordRevision) -> SessionSummary {
        let id = summary.id;
        let stored = StoredSummary {
            version: SUMMARY_VERSION,
            revision,
            summary,
        };
        let result = temporary_record(&self.session_dir(id), &stored).and_then(|file| {
            file.persist(self.summary_path(id))
                .map_err(|error| error.error)
        });
        if let Err(error) = result {
            tracing::error!(session = %id, error = %error, "无法保存会话摘要，下次读取时将重建");
        }
        stored.summary
    }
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
                .iter()
                .find_map(|turn| turn.first_user())
                .unwrap_or_else(|| panic!("Session {} has no turns", session.id));
            SessionName::temporary(first.title_text())
        });
        Self {
            id: session.id,
            project_id: session.project_id,
            title: name.text,
            name_source: name.source,
            archived: session.archived,
            updated_at: session.updated_at,
            failed: session
                .turns
                .last()
                .is_some_and(|turn| matches!(turn.status, ReplyStatus::Failed(_))),
        }
    }
}
