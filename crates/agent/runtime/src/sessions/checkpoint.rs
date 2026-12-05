use super::{Session, SessionId, SessionStore, expect_execution};
use crate::record_files::temporary_write;
use serde::Serialize;
use serde_json::Value;
use std::{
    io::{self, Write},
    path::PathBuf,
};

#[derive(Serialize)]
struct CheckpointState {
    covered_log_bytes: u64,
}

impl SessionStore {
    pub fn save_checkpoint(&self, session: &Session, items: &[Value]) {
        let _guard = self.lock();
        expect_execution(
            session.id,
            "context_checkpoint",
            self.write_checkpoint(session, items),
        );
    }

    fn checkpoint_path(&self, id: SessionId) -> PathBuf {
        self.session_dir(id).join("checkpoint.json")
    }

    fn write_checkpoint(&self, session: &Session, items: &[Value]) -> io::Result<()> {
        let _base = self.base_for_write(session.id)?;
        let state = CheckpointState {
            covered_log_bytes: session.log_bytes,
        };
        let temporary = temporary_write(&self.session_dir(session.id), |file| {
            file.write_all(b"{\"state\":")?;
            serde_json::to_writer(&mut *file, &state)?;
            file.write_all(b",\n\"items\":")?;
            serde_json::to_writer(&mut *file, items)?;
            file.write_all(b"}\n")
        })?;
        temporary
            .persist(self.checkpoint_path(session.id))
            .map_err(|error| error.error)?;
        Ok(())
    }
}
