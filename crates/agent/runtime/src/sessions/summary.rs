use super::{NameSource, Session, SessionId, SessionName, SessionStore};
use crate::{projects::ProjectId, record_files::RecordFiles};
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{Error, IgnoredAny, SeqAccess, Visitor},
};
use std::{
    cmp::Reverse,
    fmt, fs, io,
    marker::PhantomData,
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Deserialize, Serialize)]
pub struct SessionSummary {
    pub id: SessionId,
    pub project_id: Option<ProjectId>,
    pub title: String,
    pub name_source: NameSource,
    pub archived: bool,
    pub updated_at: u64,
}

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
    revision: RecordRevision,
    summary: SessionSummary,
}

#[derive(Deserialize)]
struct BaseSummary {
    id: SessionId,
    project_id: Option<ProjectId>,
    name: Option<SessionName>,
    #[serde(default)]
    archived: bool,
    updated_at: u64,
    #[serde(rename = "turns", deserialize_with = "first_turn")]
    _first: IgnoredAny,
}

#[derive(Deserialize)]
struct LegacyTitle {
    #[serde(rename = "turns", deserialize_with = "first_turn")]
    first: UserMessage,
}

#[derive(Deserialize)]
struct UserMessage {
    user: String,
}

fn first_turn<'de, D: Deserializer<'de>, T: Deserialize<'de>>(input: D) -> Result<T, D::Error> {
    struct First<T>(PhantomData<T>);

    impl<'de, T: Deserialize<'de>> Visitor<'de> for First<T> {
        type Value = T;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a nonempty sequence of chat turns")
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut turns: A) -> Result<T, A::Error> {
            let first = turns
                .next_element()?
                .ok_or_else(|| A::Error::invalid_length(0, &self))?;
            while turns.next_element::<IgnoredAny>()?.is_some() {}
            Ok(first)
        }
    }

    input.deserialize_seq(First(PhantomData))
}

impl SessionStore {
    pub(super) fn summary_path(&self, id: SessionId) -> PathBuf {
        self.files.0.join(format!("{id}.summary.json"))
    }

    fn revision(&self, id: SessionId) -> io::Result<RecordRevision> {
        let base = FileRevision::read(&self.files.path(id))?;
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
            Ok(cached) if cached.summary.id == id && cached.revision == revision => {
                return Ok(cached.summary);
            }
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                tracing::warn!(session = %id, error = %error, "无法读取会话摘要，将从会话记录重建");
            }
            _ => {}
        }
        let summary = if revision.journal.is_none() {
            SessionSummary::read_base(&self.files, id)?
        } else {
            SessionSummary::from(&self.load_unlocked(id)?)
        };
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
        let stored = StoredSummary { revision, summary };
        let result = self.files.temporary(&stored).and_then(|file| {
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

    fn read_base(files: &RecordFiles, id: SessionId) -> io::Result<Self> {
        let summary: BaseSummary = files.read(id)?;
        if summary.id != id {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("无效的会话记录 {id}"),
            ));
        }
        let name = match summary.name {
            Some(name) => name,
            None => {
                let legacy: LegacyTitle = files.read(id)?;
                SessionName::temporary(&legacy.first.user)
            }
        };
        Ok(Self {
            id,
            project_id: summary.project_id,
            title: name.text,
            name_source: name.source,
            archived: summary.archived,
            updated_at: summary.updated_at,
        })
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
            archived: session.archived,
            updated_at: session.updated_at,
        }
    }
}
