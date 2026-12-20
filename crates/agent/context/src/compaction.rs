use crate::estimate::{self, BYTES_PER_TOKEN, item_tokens, text_tokens};
use crate::progress::{ProgressNote, ProgressSnapshot};
use crate::{CHAT_DEVELOPER_MESSAGE, EffectiveContext, MemoryTool};
use agentelier_agent_models::PrefixLayout;
use agentelier_agent_session_store::{QUESTION_TOOL, RequestDelivery, Session};
use serde_json::{Value, json};
use std::{borrow::Cow, collections::HashSet};

const RETAINED_USER_TOKENS: u64 = 64_000;
const LARGE_OUTPUT_TOKENS: u64 = 1_024;

pub struct RebuiltContext {
    pub context: EffectiveContext,
    pub temporary_progress: Option<String>,
    pub archived_progress: bool,
}

pub struct CompactionHistory<'a> {
    context: &'a EffectiveContext,
    session: &'a Session,
    deferred: HashSet<&'a str>,
    layout: Option<Cow<'a, PrefixLayout>>,
    input: Cow<'a, [Value]>,
}

impl<'a> CompactionHistory<'a> {
    pub fn new(context: &'a EffectiveContext, session: &'a Session) -> Self {
        let mut deferred = HashSet::new();
        for task in session.tool_tasks().values() {
            if task.output_id.is_none()
                || (task.delivery != RequestDelivery::Succeeded
                    && (task.name == QUESTION_TOOL || MemoryTool::from_name(&task.name).is_some()))
            {
                deferred.insert(task.origin.call_id.as_str());
            }
        }
        // Keep deferred pairs entirely outside the summary, even when the output
        // is already available but must first be delivered in a regular request.
        let mut layout = context.prefix_layout().map(Cow::Borrowed);
        let overrides = context.memory_overrides();
        let input = if deferred.is_empty() {
            Cow::Borrowed(context.items())
        } else {
            let mut retained = Vec::new();
            let mut removed = Vec::new();
            for (index, item) in context.items().iter().enumerate() {
                if belongs_to(item, &deferred) {
                    removed.push(index);
                } else {
                    retained.push(overrides.get(&index).unwrap_or(item).clone());
                }
            }
            // Only positions are used for compaction. A boundary precedes the
            // item at that index, so removing that item does not shift it.
            if let Some(layout) = &mut layout {
                for (_, position) in &mut layout.to_mut().positions {
                    *position -= removed.partition_point(|index| index < position);
                }
            }
            Cow::Owned(retained)
        };
        Self {
            context,
            session,
            deferred,
            layout,
            input,
        }
    }

    pub fn items(&self) -> &[Value] {
        &self.input
    }

    pub fn tool_output_overrides(&self) -> Option<&std::collections::BTreeMap<usize, Value>> {
        matches!(self.input, Cow::Borrowed(_)).then(|| self.context.memory_overrides())
    }

    pub fn prefix_layout(&self) -> Option<&PrefixLayout> {
        self.layout.as_deref()
    }

    pub fn trim_delivered_outputs(&mut self) -> usize {
        // Materialize replacements only on the exceptional trim path. Otherwise
        // one memory result would force a deep copy of every image in history.
        if matches!(self.input, Cow::Borrowed(_)) {
            for (&index, item) in self.context.memory_overrides() {
                self.input.to_mut()[index] = item.clone();
            }
        }
        let delivered: HashSet<_> = self
            .session
            .tool_tasks()
            .values()
            .filter(|task| {
                task.delivery == RequestDelivery::Succeeded && task.name != QUESTION_TOOL
            })
            .map(|task| task.origin.call_id.as_str())
            .collect();
        let mut count = 0;
        for index in 0..self.input.len() {
            let item = &self.input[index];
            if item["type"] == "function_call_output"
                && belongs_to(item, &delivered)
                && item_tokens(item) > LARGE_OUTPUT_TOKENS
            {
                self.input.to_mut()[index]["output"] = Value::String(
                    "[Previously delivered output omitted to fit the compaction request.]".into(),
                );
                count += 1;
            }
        }
        count
    }

    pub fn rebuild(
        &self,
        summary: Vec<Value>,
        available: u64,
        progress: Option<ProgressSnapshot<'_>>,
    ) -> RebuiltContext {
        let summary_len = summary.len();
        let mut tail = summary;
        tail.extend(
            self.context
                .checkpoint_items()
                .iter()
                .filter(|item| belongs_to(item, &self.deferred))
                .cloned(),
        );
        let project = self
            .session
            .project_instructions()
            .and_then(|snapshot| snapshot.model_text())
            .as_deref()
            .map_or(0, text_tokens);
        let fixed = text_tokens(CHAT_DEVELOPER_MESSAGE)
            + self.context.tool_tokens()
            + self.context.memory_tokens()
            + project
            + tail.iter().map(item_tokens).sum::<u64>();
        let mut budget = available.saturating_sub(fixed).min(RETAINED_USER_TOKENS);
        let questions: HashSet<_> = self
            .session
            .tool_tasks()
            .values()
            .filter(|task| {
                task.name == QUESTION_TOOL && task.delivery == RequestDelivery::Succeeded
            })
            .map(|task| task.origin.call_id.as_str())
            .collect();
        let mut retained = Vec::new();
        let mut keep = HashSet::new();
        for item in self.context.checkpoint_items().iter().rev() {
            if let Some(id) = item["call_id"].as_str().filter(|id| questions.contains(id)) {
                if item["type"] == "function_call_output" && budget > 0 {
                    keep.insert(id);
                }
                if keep.contains(id) {
                    budget = budget.saturating_sub(item_tokens(item));
                    retained.push(item.clone());
                }
            } else if budget > 0
                && item["role"] == "user"
                && let Some(item) = retain_user(item, &mut budget)
            {
                retained.push(item);
            }
        }
        retained.reverse();
        // Place history before deferred pairs, before deriving memory output indices.
        let note = progress.and_then(|snapshot| snapshot.for_history(&retained));
        let archived_progress = matches!(note, Some(ProgressNote::Historical(_)));
        let temporary_progress = match note {
            Some(ProgressNote::Historical(text)) => {
                tail.insert(
                    summary_len,
                    json!({
                        "type":"message", "role":"assistant", "phase":"commentary",
                        "content":[{"type":"output_text", "text":text}],
                    }),
                );
                None
            }
            Some(ProgressNote::Temporary(text)) => Some(text),
            None => None,
        };
        retained.extend(tail);
        let mut replacement = EffectiveContext::from_items(retained);
        replacement.bind_checkpoint_memory(self.session);
        replacement.restore_project_instructions(self.session);
        RebuiltContext {
            context: replacement,
            temporary_progress,
            archived_progress,
        }
    }
}

fn belongs_to(item: &Value, ids: &HashSet<&str>) -> bool {
    matches!(
        item["type"].as_str(),
        Some("function_call" | "function_call_output")
    ) && item["call_id"].as_str().is_some_and(|id| ids.contains(id))
}

fn retain_user(item: &Value, budget: &mut u64) -> Option<Value> {
    let mut item = item.clone();
    if let Some(parts) = item["content"].as_array_mut() {
        // User text follows attachments. Keep it first when only part of the message fits.
        parts.reverse();
        parts.retain_mut(|part| {
            if *budget == 0 {
                return false;
            }
            if let Some(text) = part["text"].as_str() {
                part["text"] = Value::String(retain_text(text, budget));
            } else {
                let cost = estimate::part_bytes(part).div_ceil(BYTES_PER_TOKEN);
                if cost > *budget {
                    *budget = 0;
                    return false;
                }
                *budget -= cost;
            }
            true
        });
        if parts.is_empty() {
            return None;
        }
        parts.reverse();
    } else if let Some(text) = item["content"].as_str() {
        item["content"] = Value::String(retain_text(text, budget));
    }
    Some(item)
}

fn retain_text(text: &str, budget: &mut u64) -> String {
    let tokens = text_tokens(text).max(1);
    if tokens <= *budget {
        *budget -= tokens;
        return text.to_owned();
    }
    let kept_bytes = (*budget * BYTES_PER_TOKEN) as usize;
    *budget = 0;
    let prefix = text.floor_char_boundary(kept_bytes / 2);
    let suffix = text.ceil_char_boundary(text.len() - kept_bytes.div_ceil(2));
    let removed = (text.len() - kept_bytes).div_ceil(BYTES_PER_TOKEN as usize);
    format!(
        "{}…{removed} tokens truncated…{}",
        &text[..prefix],
        &text[suffix..]
    )
}
