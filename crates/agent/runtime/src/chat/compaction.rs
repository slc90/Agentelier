use super::request_payload;
use crate::{
    account::{Agent, ModelSendError},
    context::estimate::{BYTES_PER_TOKEN, text_tokens},
    service,
};
use agentelier_agent_models::ModelSelection;
use reqwest::Response;
use serde_json::{Value, json};

const RETAINED_USER_TOKENS: u64 = 64_000;

impl Agent {
    pub(crate) async fn compact(
        &self,
        selection: &ModelSelection,
        history: &[Value],
    ) -> Result<Vec<Value>, String> {
        let mut input = history.to_vec();
        input.push(json!({"type": "compaction_trigger"}));
        let mut payload = request_payload(selection, &input);
        payload["parallel_tool_calls"] = json!(true);
        payload["tool_choice"] = json!("auto");
        let client = service::client()?;
        let summary = self
            .send_model_request(&payload, async |body, credential, _| {
                let response = service::send_responses(&client, body, credential).await?;
                read_compaction(response).await
            })
            .await
            .map_err(service::request_error)?;
        Ok(rebuild_history(history, summary))
    }
}

async fn read_compaction(response: Response) -> Result<Value, ModelSendError<String>> {
    let mut items = Vec::new();
    service::read_events(response, |mut event| {
        match event["type"].as_str() {
            Some("response.output_item.done") if is_compaction(&event["item"]) => {
                items.push(event["item"].take());
            }
            Some("response.completed") => {
                if items.is_empty()
                    && let Some(output) = event
                        .pointer_mut("/response/output")
                        .and_then(Value::as_array_mut)
                {
                    items.extend(
                        output
                            .iter_mut()
                            .filter(|item| is_compaction(item))
                            .map(Value::take),
                    );
                }
                let [summary] = items.as_mut_slice() else {
                    return Err(service::protocol_error(format!(
                        "压缩完成事件应包含一个压缩项，实际收到 {} 个",
                        items.len()
                    )));
                };
                if summary["encrypted_content"]
                    .as_str()
                    .is_none_or(str::is_empty)
                {
                    return Err(service::protocol_error("压缩项缺少有效的加密内容"));
                }
                return Ok(Some(summary.take()));
            }
            _ => {}
        }
        Ok(None)
    })
    .await
}

fn is_compaction(item: &Value) -> bool {
    matches!(
        item["type"].as_str(),
        Some("compaction" | "compaction_summary")
    )
}

fn rebuild_history(history: &[Value], summary: Value) -> Vec<Value> {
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
