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
}

pub struct SessionStore {
    directory: PathBuf,
}

impl SessionStore {
    pub fn new(directory: PathBuf) -> Self {
        Self { directory }
    }

    pub fn accept_first(&self, selection: ModelSelection, user: String) -> io::Result<Session> {
        let session = Session {
            id: SessionId::new_v4(),
            selection,
            turns: vec![Turn { user }],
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

    fn temporary(&self, session: &Session) -> io::Result<NamedTempFile> {
        let mut file = NamedTempFile::new_in(&self.directory)?;
        serde_json::to_writer(&mut file, session)?;
        file.flush()?;
        file.as_file().sync_all()?;
        Ok(file)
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
