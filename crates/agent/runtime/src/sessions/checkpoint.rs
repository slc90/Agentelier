use super::{SendRestriction, Session, SessionId, SessionStore, expect_execution};
use crate::context::EffectiveContext;
use agentelier_agent_records::{read_record, temporary_write};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs::File,
    io::{self, BufRead, BufReader, Read, Write},
    path::PathBuf,
};

const STATE_PREFIX: &[u8] = b"{\"state\":";
const STATE_SUFFIX: &[u8] = b",\n";
const MAX_STATE_BYTES: u64 = 1_024;

#[derive(Deserialize, Serialize)]
struct CheckpointState {
    covered_log_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    send_restriction: Option<SendRestriction>,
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

    pub(crate) fn persisted_send_restriction(
        &self,
        id: SessionId,
    ) -> io::Result<Option<SendRestriction>> {
        let _guard = self.lock();
        self.read_send_restriction(id)
    }

    pub(super) fn read_send_restriction(
        &self,
        id: SessionId,
    ) -> io::Result<Option<SendRestriction>> {
        let file = match File::open(self.checkpoint_path(id)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            result => result?,
        };
        let mut header = Vec::new();
        BufReader::new(file.take(MAX_STATE_BYTES)).read_until(b'\n', &mut header)?;
        let state = header
            .strip_prefix(STATE_PREFIX)
            .and_then(|state| state.strip_suffix(STATE_SUFFIX))
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("会话 {id} 的检查点状态无效"),
                )
            })?;
        let state: CheckpointState = serde_json::from_slice(state)?;
        Ok(state.send_restriction)
    }

    pub(crate) fn save_checkpoint(
        &self,
        session: &mut Session,
        items: &[Value],
        send_restriction: Option<SendRestriction>,
    ) {
        let _guard = self.lock();
        let state = CheckpointState {
            covered_log_bytes: session.log_bytes,
            send_restriction,
        };
        expect_execution(
            session.id,
            "context_checkpoint",
            self.write_checkpoint(session.id, &state, items),
        );
        session.send_restriction = send_restriction;
    }

    fn checkpoint_path(&self, id: SessionId) -> PathBuf {
        self.session_dir(id).join("checkpoint.json")
    }

    fn write_checkpoint(
        &self,
        id: SessionId,
        state: &CheckpointState,
        items: &[Value],
    ) -> io::Result<()> {
        let _base = self.base_for_write(id)?;
        let temporary = temporary_write(&self.session_dir(id), |file| {
            file.write_all(STATE_PREFIX)?;
            serde_json::to_writer(&mut *file, state)?;
            file.write_all(STATE_SUFFIX)?;
            file.write_all(b"\"items\":")?;
            serde_json::to_writer(&mut *file, items)?;
            file.write_all(b"}\n")
        })?;
        temporary
            .persist(self.checkpoint_path(id))
            .map_err(|error| error.error)?;
        Ok(())
    }
}
