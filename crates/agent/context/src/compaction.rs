use crate::estimate::{BYTES_PER_TOKEN, text_tokens};
use serde_json::Value;

const RETAINED_USER_TOKENS: u64 = 64_000;

pub fn rebuild_history(history: &[Value], summary: Value) -> Vec<Value> {
    let mut budget = RETAINED_USER_TOKENS;
    let mut retained = Vec::new();
    // The current chat protocol submits user text and has no pinned messages or local tool outputs.
    for item in history.iter().rev().filter(|item| item["role"] == "user") {
        if budget == 0 {
            break;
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
    retained.push(summary);
    retained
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
