use super::{CacheUsage, ImageSettings, InputItem, RequestInput, RequestPayload, developer};
use agentelier_agent_models::{
    ChatChannel, ModelSelection, PrefixAddition as Addition, PrefixLayout, ReplaySettings,
};
use serde::Serialize;
use serde_json::{Value, value::RawValue};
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
            Some("compaction_trigger") => "compaction_trigger",
            Some("compaction" | "compaction_summary") => "compaction",
            _ => "other",
        };
        Self {
            digest: fingerprint(value),
            kind,
        }
    }
}

#[derive(Default)]
struct Batch<'a> {
    tools: Vec<&'a RawValue>,
    skills: Vec<&'a str>,
    instructions: Vec<&'a str>,
    memory: String,
}

pub(super) struct Snapshot {
    replay: ReplaySettings,
    input_tokens: Option<u64>,
    settings: Hash,
    tools: Hash,
    declarations: BTreeMap<String, (Addition, usize)>,
    items: Vec<Item>,
    positions: Vec<(Addition, usize)>,
}

impl Snapshot {
    pub(super) fn prepare<'a>(
        payload: &mut RequestPayload<'a>,
        input: &RequestInput<'a>,
        channel: ChatChannel,
        selected: &ModelSelection,
        compact: bool,
    ) -> Self {
        let old = input
            .prefix_layout
            .or(input.previous_tool_layout)
            .and_then(|layout| layout.replay.as_ref())
            .filter(|old| old.channel == channel && old.model == selected.model);
        let rejected = old.is_some_and(|old| old.image_rejected);
        let image_compression = old
            .filter(|_| !rejected && channel == ChatChannel::Api)
            .and_then(|old| old.image_compression);
        payload.settings.image = image_compression.map(|enabled| ImageSettings {
            context_compression: if enabled { "enabled" } else { "disabled" },
        });
        let replay = ReplaySettings {
            channel,
            model: selected.model.clone(),
            image_compression,
            image_rejected: rejected,
        };
        let positions = Self::insert_additions(payload, input);
        if compact {
            payload.input.push(InputItem::Model(Cow::Owned(
                serde_json::json!({"type":"compaction_trigger"}),
            )));
        }
        let declarations = input
            .tools
            .additional
            .iter()
            .zip(&positions)
            .map(|(tool, position)| (tool.name.clone(), *position))
            .collect();
        Self {
            declarations,
            replay,
            input_tokens: None,
            positions,
            settings: fingerprint(&payload.settings),
            tools: Sha256::digest(payload.settings.tools.get()).into(),
            items: Self::input_items(payload),
        }
    }

    fn insert_additions<'a>(
        payload: &mut RequestPayload<'a>,
        input: &RequestInput<'a>,
    ) -> Vec<(Addition, usize)> {
        // Positions count history items only. Always source the definitions from
        // this request so a disconnected server cannot leave a callable tool behind.
        let history_len = input.items.len();
        // Seed tools once, before the changing summary and the growing suffix of
        // retained messages. Never move live instructions or memory with them.
        let summary = input
            .prefix_layout
            .is_none()
            .then(|| {
                input
                    .items
                    .iter()
                    .position(super::compaction::is_compaction)
            })
            .flatten();
        let tool_anchor = summary
            .and_then(|end| {
                input.items[..end]
                    .iter()
                    .position(|item| item["role"] == "user")
            })
            .map_or(history_len, |index| index + 1);
        let mut retained: HashMap<_, _> = input
            .previous_tool_layout
            .into_iter()
            .flat_map(|layout| &layout.positions)
            .copied()
            .filter(|&(key, position)| {
                matches!(key, Addition::Tool(_))
                    && summary.is_some_and(|end| (tool_anchor..=end).contains(&position))
                    && input.items[position - 1]["role"] == "user"
            })
            .collect();
        // Without the original anchor, positions can refer to an uncompacted
        // conversation that included assistant and tool output between users.
        if !retained.values().any(|&position| position == tool_anchor) {
            retained.clear();
        }
        let new_batch = if retained.is_empty() {
            tool_anchor
        } else {
            summary
                .filter(|end| !retained.values().any(|position| position == end))
                .unwrap_or(history_len)
        };
        let previous: HashMap<_, _> = input
            .prefix_layout
            .into_iter()
            .flat_map(|layout| layout.positions.iter().copied())
            .collect();
        let mut positions = Vec::with_capacity(previous.len());
        let mut groups = BTreeMap::<usize, Batch>::new();
        let mut locate = |key, default_position| {
            let position = previous
                .get(&key)
                .copied()
                .filter(|&index| index <= history_len)
                .unwrap_or(default_position);
            positions.push((key, position));
            position
        };
        for tool in &input.tools.additional {
            let key = Addition::Tool(Sha256::digest(tool.encoded.get()).into());
            let position = locate(
                key,
                if !tool.persistent {
                    history_len
                } else {
                    retained.get(&key).copied().unwrap_or(new_batch)
                },
            );
            groups
                .entry(position)
                .or_default()
                .tools
                .push(&tool.encoded);
        }
        for row in input.skill_index {
            let position = locate(Addition::Skill(fingerprint(row)), history_len);
            groups.entry(position).or_default().skills.push(row);
        }
        for block in input.task_instructions {
            let position = locate(Addition::Instruction(fingerprint(block)), history_len);
            groups.entry(position).or_default().instructions.push(block);
        }
        if let Some(rows) = input.memory_summary {
            for row in rows {
                let position = locate(Addition::Memory(fingerprint(row)), history_len);
                groups.entry(position).or_default().memory.push_str(row);
            }
        }
        let header = payload.input.len() - history_len;
        for (position, batch) in groups.into_iter().rev() {
            let index = header + position;
            // Expiring instructions must not rewrite the skill catalog. Preserve
            // each row as a separate item even at a shared history boundary.
            let blocks = batch
                .skills
                .into_iter()
                .chain(batch.instructions)
                .map(|row| InputItem::Model(Cow::Owned(developer(row))));
            payload.input.splice(index..index, blocks);
            if !batch.memory.is_empty() {
                payload.input.insert(
                    index,
                    InputItem::Model(Cow::Owned(developer(&batch.memory))),
                );
            }
            if !batch.tools.is_empty() {
                payload.input.insert(
                    index,
                    InputItem::AdditionalTools {
                        role: "developer",
                        tools: batch.tools,
                        kind: "additional_tools",
                    },
                );
            }
        }
        // The snapshot expires at the turn boundary. Keep retained history and
        // the summary ahead of it, without shifting saved history positions.
        if let Some(progress) = input.task_progress {
            let Some(summary) = payload.input.iter().rposition(|item| {
                matches!(item, InputItem::Model(value) if super::compaction::is_compaction(value))
            }) else {
                panic!("Task progress requires a compaction summary");
            };
            payload.input.insert(
                summary + 1,
                InputItem::Model(Cow::Owned(serde_json::json!({
                    "type":"message", "role":"assistant", "phase":"commentary",
                    "content":[{"type":"output_text", "text":progress}],
                }))),
            );
        }
        positions
    }

    fn input_items(payload: &RequestPayload<'_>) -> Vec<Item> {
        payload
            .input
            .iter()
            .map(|item| match item {
                InputItem::Model(value) => Item::new(value),
                InputItem::AdditionalTools { .. } => Item {
                    digest: fingerprint(item),
                    kind: "additional_tools",
                },
            })
            .collect()
    }

    pub(super) fn replace_input(&mut self, payload: &RequestPayload<'_>) {
        self.items = Self::input_items(payload);
        self.settings = fingerprint(&payload.settings);
        if payload.image_rejected {
            self.replay.image_rejected = true;
            self.replay.image_compression = None;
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

    pub(super) fn layout(&mut self) -> PrefixLayout {
        PrefixLayout {
            replay: Some(self.replay.clone()),
            items: self.items.len(),
            digest: self.digest(self.items.len(), &[]),
            positions: std::mem::take(&mut self.positions),
        }
    }

    pub(super) fn matches_layout(&self, layout: &PrefixLayout) -> bool {
        layout.items <= self.items.len() && self.digest(layout.items, &[]) == layout.digest
    }

    fn report_additions(&self, session: &str, layout: &PrefixLayout, request_kind: &str) {
        if layout.positions == self.positions {
            return;
        }
        let changes = |from: &[(Addition, usize)], to: &[(Addition, usize)]| {
            let existing: std::collections::HashSet<_> = from.iter().collect();
            let mut counts = [0usize; 4];
            for entry in to.iter().filter(|entry| !existing.contains(entry)) {
                let index = match entry.0 {
                    Addition::Tool(_) => 0,
                    Addition::Skill(_) => 1,
                    Addition::Instruction(_) => 2,
                    Addition::Memory(_) => 3,
                };
                counts[index] += 1;
            }
            counts
        };
        let added = changes(&layout.positions, &self.positions);
        let removed = changes(&self.positions, &layout.positions);
        tracing::debug!(
            session,
            request_kind,
            ?added,
            ?removed,
            "动态输入位置发生变化，按工具、技能索引、任务指令、记忆统计"
        );
    }

    pub(super) fn report(
        &mut self,
        session: &str,
        previous: Option<&Self>,
        layout: Option<&PrefixLayout>,
        usage: CacheUsage,
        request_kind: &str,
    ) {
        if let Some(layout) = layout {
            self.report_additions(session, layout, request_kind);
        }
        if let Some(previous) = previous
            && previous.declarations != self.declarations
        {
            let mut loaded = Vec::new();
            let mut changed = Vec::new();
            let mut moved = Vec::new();
            for (name, (key, position)) in &self.declarations {
                match previous.declarations.get(name) {
                    None => loaded.push(name),
                    Some((old, _)) if old != key => changed.push(name),
                    Some((_, old)) if old != position => moved.push(name),
                    _ => {}
                }
            }
            let withdrawn: Vec<_> = previous
                .declarations
                .keys()
                .filter(|name| !self.declarations.contains_key(*name))
                .collect();
            tracing::debug!(
                session,
                request_kind,
                ?loaded,
                ?changed,
                ?moved,
                ?withdrawn,
                layout_reset = layout.is_none(),
                "按需工具声明变化"
            );
        }
        self.input_tokens = usage.input;
        if !self.replay.image_rejected && self.replay.channel == ChatChannel::Api {
            self.replay.image_compression = usage.image.or(self.replay.image_compression);
        }
        let baseline = previous
            .filter(|p| {
                p.replay.channel == self.replay.channel && p.replay.model == self.replay.model
            })
            .and_then(|p| p.input_tokens);
        let valid = usage
            .input
            .zip(usage.cached)
            .filter(|(i, c)| *i != 0 && c <= i);
        let history = valid.zip(baseline).map(|((i, c), p)| (i.min(p), c.min(p)));
        tracing::debug!(session, request_kind, model = self.replay.model, input_tokens = ?usage.input,
            cached_tokens = ?usage.cached, cache_write_tokens = ?usage.written,
            uncached_tokens = ?valid.map(|(i,c)|i-c), previous_input = ?baseline,
            estimated_new = ?usage.input.zip(baseline).map(|(i,p)|i.saturating_sub(p)),
            estimated_history = ?history.map(|(total,_)|total), estimated_unreused = ?history.map(|(total,hit)|total-hit),
            image_compression = ?usage.image, replay_image = ?self.replay.image_compression, image_rejected = self.replay.image_rejected,
            "模型输入缓存用量");
        let previous_items = previous.map_or(&[][..], |p| p.items.as_slice());
        let common = previous_items
            .iter()
            .zip(&self.items)
            .take_while(|(a, b)| a.digest == b.digest)
            .count();
        let change = match previous {
            None if request_kind == "compaction" => "unavailable",
            None => return,
            Some(p) if self.tools != p.tools => "tools",
            Some(p) if self.settings != p.settings => "settings",
            Some(_) if common < previous_items.len() => "rewrite",
            Some(_) if request_kind == "compaction" => "append",
            Some(_) => return,
        };
        let short = |hash: &Hash| {
            let (head, _) = hash
                .split_first_chunk()
                .unwrap_or_else(|| panic!("Incomplete SHA-256 digest"));
            u64::from_be_bytes(*head)
        };
        tracing::debug!(
            session, request_kind, change, common_items = common, previous_items = previous_items.len(),
            input_items = self.items.len(), tools_hash = short(&self.tools),
            additional_tools = self.positions.iter().filter(|(item, _)| matches!(item, Addition::Tool(_))).count(),
            skill_blocks = self.positions.iter().filter(|(item, _)| matches!(item, Addition::Skill(_))).count(),
            task_blocks = self.positions.iter().filter(|(item, _)| matches!(item, Addition::Instruction(_))).count(),
            memory_rows = self.positions.iter().filter(|(item, _)| matches!(item, Addition::Memory(_))).count(),
            developer_hash = ?self.items.first().map(|item| short(&item.digest)),
            previous_kind = ?previous_items.get(common).map(|item| item.kind),
            next_kind = ?self.items.get(common).map(|item| item.kind),
            "已比较模型请求与上次完整响应的前缀"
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
