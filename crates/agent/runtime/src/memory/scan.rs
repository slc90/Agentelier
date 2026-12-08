use super::Memory;
use agentelier_agent_session_store::{SavedTurnRange, SessionId, SessionStore, TurnId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io};

#[derive(Clone, Default, Deserialize, Serialize)]
pub(super) struct ScanProgress {
    offsets: BTreeMap<SessionId, u64>,
}

impl ScanProgress {
    pub(super) fn through(
        &self,
        ranges: &[SavedTurnRange],
        live: &std::collections::BTreeSet<SessionId>,
    ) -> io::Result<Self> {
        let mut offsets = self.offsets.clone();
        offsets.retain(|id, _| live.contains(id));
        for range in ranges.iter().filter(|range| live.contains(&range.session)) {
            let offset = offsets.entry(range.session).or_default();
            if *offset != range.from {
                return Err(io::Error::other("待整理日志的位置已经变化，请重新扫描"));
            }
            *offset = range.through;
        }
        Ok(Self { offsets })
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
        let scan = self.published().scan.clone();
        store.scan_memory_turns(&scan.offsets)
    }
}
