use super::Memory;
use agentelier_agent_records::{read_record, temporary_record};
use agentelier_agent_session_store::{SavedTurnRange, SessionId, SessionStore, TurnId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, io, path::Path};

const SCAN_ORIGIN: &str = "scan-origin.json";

#[derive(Deserialize, Serialize)]
pub(super) struct ScanProgress {
    offsets: BTreeMap<SessionId, u64>,
}

impl ScanProgress {
    pub(super) fn open(root: &Path, store: &SessionStore) -> io::Result<Self> {
        let path = root.join(SCAN_ORIGIN);
        match read_record(&path) {
            Ok(progress) => Ok(progress),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let progress = Self {
                    offsets: store.memory_start_positions()?,
                };
                fs::create_dir_all(root)?;
                temporary_record(root, &progress)?.persist(&path)?;
                Ok(progress)
            }
            Err(error) => Err(error),
        }
    }
}

#[derive(Serialize, JsonSchema)]
pub struct MemoryScanRange {
    #[schemars(with = "String")]
    session: SessionId,
    from: u64,
    through: u64,
    turns: Vec<MemoryScanTurn>,
}

#[derive(Serialize, JsonSchema)]
struct MemoryScanTurn {
    #[schemars(with = "String")]
    id: TurnId,
    ended_at: u64,
}

impl From<SavedTurnRange> for MemoryScanRange {
    fn from(range: SavedTurnRange) -> Self {
        Self {
            session: range.session,
            from: range.from,
            through: range.through,
            turns: range
                .turns
                .into_iter()
                .map(|turn| MemoryScanTurn {
                    id: turn.id,
                    ended_at: turn.ended_at,
                })
                .collect(),
        }
    }
}

impl Memory {
    pub(crate) fn scan(&self, store: &SessionStore) -> io::Result<Vec<SavedTurnRange>> {
        store.scan_memory_turns(&self.scan.offsets)
    }
}
