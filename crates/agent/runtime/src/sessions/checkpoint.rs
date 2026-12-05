use super::{Session, SessionId, SessionStore, expect_execution};
use crate::{
    context::EffectiveContext,
    record_files::{read_record, temporary_write},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    io::{self, Write},
    path::PathBuf,
};

#[derive(Deserialize, Serialize)]
struct CheckpointState {
    covered_log_bytes: u64,
}

#[derive(Deserialize)]
struct Checkpoint {
    state: CheckpointState,
    items: Vec<Value>,
}

impl SessionStore {
    pub(crate) fn restore_context(&self, session: &Session) -> EffectiveContext {
        let _guard = self.lock();
        expect_execution(session.id, "context_restore", self.read_context(session))
    }

    fn read_context(&self, session: &Session) -> io::Result<EffectiveContext> {
        let checkpoint: Checkpoint = match read_record(&self.checkpoint_path(session.id)) {
            Err(reason) if reason.kind() == io::ErrorKind::NotFound => {
                tracing::debug!(session = %session.id, "从完整会话记录恢复有效上下文");
                return Ok(EffectiveContext::restore(session));
            }
            result => result?,
        };
        let covered_log_bytes = checkpoint.state.covered_log_bytes;
        let mut context = EffectiveContext::from_items(checkpoint.items);
        self.replay_context_suffix(session, covered_log_bytes, &mut context)?;
        tracing::debug!(session = %session.id, covered_log_bytes, input_items = context.items().len(),
            current_tokens = context.measure([]).current, "从检查点和后续记录恢复有效上下文");
        Ok(context)
    }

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
