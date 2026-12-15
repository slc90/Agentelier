use super::RequestPayload;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard},
};

const RECENT_SESSIONS: usize = 32;
type Hash = [u8; 32];

pub(super) fn fingerprint(value: &(impl Serialize + ?Sized)) -> Hash {
    let mut digest = Sha256::new();
    serde_json::to_writer(&mut digest, value)
        .unwrap_or_else(|error| panic!("Cannot fingerprint model input: {error}"));
    digest.finalize().into()
}

struct Item {
    digest: Hash,
    kind: &'static str,
}

impl Item {
    fn new(value: &Value) -> Self {
        let kind = match value["type"].as_str() {
            Some("message") => match value["role"].as_str() {
                Some("developer") => "developer",
                Some("user") => "user",
                _ => "assistant",
            },
            Some("function_call_output") if value["output"].is_array() => "media_output",
            Some("function_call_output") => "tool_output",
            Some("function_call") => "tool_call",
            Some("additional_tools") => "additional_tools",
            Some("reasoning") => "reasoning",
            Some("compaction" | "compaction_summary") => "compaction",
            _ => "other",
        };
        Self {
            digest: fingerprint(value),
            kind,
        }
    }
}

pub(super) struct Snapshot {
    settings: Hash,
    tools: Hash,
    items: Vec<Item>,
    tool_positions: HashMap<Hash, usize>,
}

impl Snapshot {
    pub(super) fn prepare(
        payload: &mut RequestPayload<'_>,
        history_len: usize,
        additional_tools: &[Value],
        previous: Option<&Self>,
    ) -> Self {
        // Positions count history items only. Always source the definitions from
        // this request so a disconnected server cannot leave a callable tool behind.
        let mut tool_positions = HashMap::new();
        let mut groups = BTreeMap::<usize, Vec<&Value>>::new();
        for tool in additional_tools {
            let digest = fingerprint(tool);
            let position = previous
                .and_then(|p| p.tool_positions.get(&digest))
                .copied()
                .filter(|&index| index <= history_len)
                .unwrap_or(history_len);
            tool_positions.insert(digest, position);
            groups.entry(position).or_default().push(tool);
        }
        let header = payload.input.len() - history_len;
        for (position, tools) in groups.into_iter().rev() {
            payload.input.insert(
                header + position,
                Cow::Owned(json!({
                    "type": "additional_tools", "role": "developer", "tools": tools,
                })),
            );
        }
        Self {
            tool_positions,
            settings: fingerprint(&payload.settings),
            tools: fingerprint(payload.settings.tools),
            items: payload.input.iter().map(|item| Item::new(item)).collect(),
        }
    }

    pub(super) fn append(&mut self, output: &[Value]) {
        self.items.extend(output.iter().map(Item::new));
    }

    // Only full SHA-256 digests participate in resume decisions.
    pub(super) fn digest(&self, count: usize, output: &[Value]) -> Hash {
        let mut digest = Sha256::new();
        digest.update(self.settings);
        for item in &self.items[..count] {
            digest.update(item.digest);
        }
        for item in output {
            digest.update(fingerprint(item));
        }
        digest.finalize().into()
    }

    pub(super) fn report(&self, session: &str, previous: Option<&Self>) {
        let previous_items = previous.map_or(&[][..], |p| p.items.as_slice());
        let common = previous_items
            .iter()
            .zip(&self.items)
            .take_while(|(a, b)| a.digest == b.digest)
            .count();
        let change = match previous {
            None => "cold",
            Some(p) if self.tools != p.tools => "tools",
            Some(p) if self.settings != p.settings => "settings",
            Some(_) if common < previous_items.len() => "rewrite",
            Some(_) if common == self.items.len() => "unchanged",
            Some(_) => "append",
        };
        let short = |hash: &Hash| {
            let (head, _) = hash
                .split_first_chunk()
                .unwrap_or_else(|| panic!("Incomplete SHA-256 digest"));
            u64::from_be_bytes(*head)
        };
        tracing::debug!(
            session, change, common_items = common, previous_items = previous_items.len(),
            input_items = self.items.len(), tools_hash = short(&self.tools),
            additional_tools = self.tool_positions.len(),
            developer_hash = ?self.items.first().map(|item| short(&item.digest)),
            previous_kind = ?previous_items.get(common).map(|item| item.kind),
            next_kind = ?self.items.get(common).map(|item| item.kind),
            "已比较普通请求与上次完整响应的前缀"
        );
    }
}

#[derive(Default)]
pub(crate) struct History(Mutex<VecDeque<(String, Arc<Snapshot>)>>);

impl History {
    fn entries(&self) -> MutexGuard<'_, VecDeque<(String, Arc<Snapshot>)>> {
        self.0
            .lock()
            .unwrap_or_else(|_| panic!("Chat prefix history was poisoned"))
    }

    pub(super) fn previous(&self, session: &str) -> Option<Arc<Snapshot>> {
        self.entries()
            .iter()
            .find(|(key, _)| key == session)
            .map(|(_, value)| Arc::clone(value))
    }

    pub(super) fn remember(&self, session: &str, snapshot: Snapshot) {
        let mut entries = self.entries();
        entries.retain(|(key, _)| key != session);
        if entries.len() == RECENT_SESSIONS {
            entries.pop_front();
        }
        entries.push_back((session.to_owned(), Arc::new(snapshot)));
    }

    pub(crate) fn forget(&self, session: &str) {
        self.entries().retain(|(key, _)| key != session);
    }
}
