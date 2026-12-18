use super::{
    HistoryMessage, SendRestriction, Session, SessionId, SessionStore, ToolOutput, expect_execution,
};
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
    #[serde(default)]
    project_instructions_initialized: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    send_restriction: Option<SendRestriction>,
}

#[derive(Deserialize)]
struct Checkpoint {
    state: CheckpointState,
    items: Vec<Value>,
}

pub enum ContextSource<'a> {
    History(&'a Session),
    Checkpoint {
        items: Vec<Value>,
        project_instructions_initialized: bool,
    },
}

pub enum ContextEvent<'a> {
    ProjectInstructionsInitialized,
    Message(&'a HistoryMessage),
    ToolOutput(&'a ToolOutput),
    TurnStopped,
}

impl SessionStore {
    pub fn restore_context<T>(
        &self,
        session: &Session,
        initialize: impl FnOnce(ContextSource<'_>) -> T,
        mut append: impl FnMut(&mut T, ContextEvent<'_>),
    ) -> T {
        let checkpoint = {
            let _guard = self.lock();
            read_record(&self.checkpoint_path(session.id))
        };
        expect_execution(
            session.id,
            "context_restore",
            (|| {
                let checkpoint: Checkpoint = match checkpoint {
                    Err(reason) if reason.kind() == io::ErrorKind::NotFound => {
                        tracing::debug!(session = %session.id, "从完整会话记录恢复有效上下文");
                        return Ok(initialize(ContextSource::History(session)));
                    }
                    result => result?,
                };
                let covered_log_bytes = checkpoint.state.covered_log_bytes;
                let mut context = initialize(ContextSource::Checkpoint {
                    items: checkpoint.items,
                    project_instructions_initialized: checkpoint
                        .state
                        .project_instructions_initialized,
                });
                self.replay_context_suffix(session, covered_log_bytes, |event| {
                    append(&mut context, event);
                })?;
                tracing::debug!(session = %session.id, covered_log_bytes, "已读取检查点和后续记录");
                Ok(context)
            })(),
        )
    }

    pub fn replay_after_compaction(
        &self,
        covered: &Session,
        session: &Session,
        append: impl FnMut(ContextEvent<'_>),
    ) {
        assert_eq!(session.id, covered.id);
        expect_execution(
            session.id,
            "compaction_replay",
            self.replay_context_suffix(session, covered.log_bytes, append),
        );
    }

    pub fn persisted_send_restriction(&self, id: SessionId) -> io::Result<Option<SendRestriction>> {
        let _guard = self.lock();
        self.read_send_restriction(&self.read_base(id)?)
    }

    pub(super) fn read_send_restriction(
        &self,
        session: &Session,
    ) -> io::Result<Option<SendRestriction>> {
        if !session.channel.supports(&session.selection) {
            return Ok(Some(SendRestriction::UnsupportedEffort));
        }
        let id = session.id;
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

    pub fn save_checkpoint(
        &self,
        session: &mut Session,
        covered: &Session,
        items: &[Value],
        send_restriction: Option<SendRestriction>,
    ) {
        assert_eq!(session.id, covered.id);
        assert!(session.is_at_least_as_recent_as(covered));
        let _guard = self.lock();
        // A tool output can land between request preparation and the in-flight guard.
        // Only advance past entries that were actually in the compaction snapshot.
        let state = CheckpointState {
            covered_log_bytes: covered.log_bytes,
            project_instructions_initialized: covered.project_instructions().is_some(),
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
