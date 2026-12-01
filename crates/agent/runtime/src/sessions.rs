use crate::models::ModelSelection;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
use tempfile::NamedTempFile;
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
    directory: PathBuf,
}

impl SessionStore {
    pub fn new(directory: PathBuf) -> Self {
        Self { directory }
    }

    pub fn load(&self, id: SessionId) -> io::Result<Session> {
        let session: Session =
            serde_json::from_reader(io::BufReader::new(fs::File::open(self.path(id))?))?;
        if session.id != id || session.turns.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("无效的会话记录 {id}"),
            ));
        }
        Ok(session)
    }

    pub fn recent(&self) -> io::Result<Vec<SessionSummary>> {
        let files = match fs::read_dir(&self.directory) {
            Ok(files) => files,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut entries = Vec::new();
        for entry in files {
            let path = entry?.path();
            if path
                .extension()
                .is_some_and(|extension| extension == "json")
                && let Some(id) = path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .and_then(|stem| stem.parse().ok())
            {
                entries.push(SessionSummary::from(&self.load(id)?));
            }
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
        fs::create_dir_all(&self.directory)?;
        self.temporary(&session)?
            .persist_noclobber(self.path(session.id))
            .map_err(|error| error.error)?;
        Ok(session)
    }

    fn path(&self, id: SessionId) -> PathBuf {
        self.directory.join(format!("{id}.json"))
    }

    pub fn accept_next(&self, current: &Session, user: String) -> io::Result<Session> {
        let mut next = current.clone();
        next.turns.push(Turn { user, reply: None });
        next.updated_at = now();
        self.save(&next)?;
        Ok(next)
    }

    pub fn save(&self, session: &Session) -> io::Result<()> {
        self.temporary(session)?
            .persist(self.path(session.id))
            .map_err(|error| error.error)?;
        Ok(())
    }

    fn temporary(&self, session: &Session) -> io::Result<NamedTempFile> {
        let mut file = NamedTempFile::new_in(&self.directory)?;
        serde_json::to_writer(&mut file, session)?;
        file.flush()?;
        file.as_file().sync_all()?;
        Ok(file)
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

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_else(|reason| panic!("System clock precedes Unix epoch: {reason}"))
        .as_millis()
        .try_into()
        .unwrap_or_else(|_| panic!("Session timestamp overflow"))
}
