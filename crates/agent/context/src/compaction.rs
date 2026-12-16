use crate::EffectiveContext;
use crate::estimate::{BYTES_PER_TOKEN, text_tokens};
use agentelier_agent_session_store::{QUESTION_TOOL, RequestDelivery, Session};
use serde_json::Value;
use std::collections::HashSet;

const RETAINED_USER_TOKENS: u64 = 64_000;

pub fn rebuild_history(
    context: &EffectiveContext,
    summary: Vec<Value>,
    session: &Session,
) -> EffectiveContext {
    let mut budget = RETAINED_USER_TOKENS;
    let mut retained = Vec::new();
    let questions: HashSet<_> = session
        .tool_tasks()
        .values()
        .filter(|task| task.name == QUESTION_TOOL)
        .map(|task| task.origin.call_id.as_str())
        .collect();
    let mut keep: HashSet<_> = session
        .tool_tasks()
        .values()
        .filter(|task| task.name == QUESTION_TOOL && task.delivery != RequestDelivery::Succeeded)
        .map(|task| task.origin.call_id.as_str())
        .collect();
    for item in context.checkpoint_items().iter().rev() {
        if let Some(id) = item["call_id"].as_str().filter(|id| questions.contains(id)) {
            if item["type"] == "function_call_output" && budget > 0 {
                keep.insert(id);
            }
            if keep.contains(id) {
                budget = budget.saturating_sub(text_tokens(&item.to_string()));
                retained.push(item.clone());
            }
            continue;
        }
        if budget == 0 || item["role"] != "user" {
            continue;
        }
        let mut item = item.clone();
        if let Some(parts) = item["content"].as_array_mut() {
            parts.retain_mut(|part| {
                if let Some(text) = part["text"].as_str() {
                    if budget == 0 {
                        return false;
                    }
                    let kept = retain_text(text, &mut budget);
                    part["text"] = Value::String(kept);
                }
                true
            });
            if parts.is_empty() {
                continue;
            }
        } else if let Some(text) = item["content"].as_str() {
            item["content"] = Value::String(retain_text(text, &mut budget));
        }
        retained.push(item);
    }
    retained.reverse();
    retained.extend(summary);
    // Results omitted from compaction still need delivery in the next ordinary request.
    retained.extend(context.undelivered_memory_items(session).cloned());
    let mut replacement = EffectiveContext::from_items(retained);
    replacement.bind_checkpoint_memory(session);
    replacement.restore_project_instructions(session);
    replacement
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
