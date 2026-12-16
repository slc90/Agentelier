use super::{OutputBoundary, RequestInput, RequestSource, ResponseReader, request_payload};
use crate::{client::CodexClient, service};
use agentelier_agent_models::{ChatChannel, ModelSelection};
use reqwest::Response;
use serde_json::{Value, json};

impl CodexClient {
    pub async fn compact(
        &self,
        channel: ChatChannel,
        selection: &ModelSelection,
        context: RequestInput<'_>,
    ) -> Result<Vec<Value>, String> {
        let mut payload = request_payload(self, channel, selection, &context);
        payload.input.push(std::borrow::Cow::Owned(
            json!({"type": "compaction_trigger"}),
        ));
        payload.parallel_tool_calls = Some(true);
        payload.tool_choice = Some("auto");
        let mut items = self
            .stream_request(channel, &payload, None, true, CompactionReader)
            .await?;
        if channel == ChatChannel::Api
            && selection.effort == "persistent"
            && !items
                .iter()
                .any(|item| item["type"] == "reasoning_deadline")
            && let Some(deadline) = context
                .items
                .iter()
                .rev()
                .take_while(|item| item["phase"] != "final_answer")
                .find(|item| item["type"] == "reasoning_deadline")
        {
            items.push(deadline.clone());
        }
        Ok(items)
    }
}

struct CompactionReader;

impl ResponseReader for CompactionReader {
    type Output = Vec<Value>;

    async fn read(
        &mut self,
        response: &mut Response,
        boundary: &mut OutputBoundary,
        _: RequestSource,
        _: bool,
    ) -> Result<Self::Output, service::SendError> {
        let mut items = Vec::new();
        service::read_events(response, |mut event| {
            match event["type"].as_str() {
                Some("response.output_item.done") if retained(&event["item"]) => {
                    boundary.mark_started();
                    items.push(event["item"].take());
                }
                Some("response.completed") => {
                    if let Some(output) = event
                        .pointer_mut("/response/output")
                        .and_then(Value::as_array_mut)
                        .filter(|output| output.iter().any(is_compaction))
                    {
                        items.clear();
                        items.extend(
                            output
                                .iter_mut()
                                .filter(|item| retained(item))
                                .map(Value::take),
                        );
                    }
                    let summaries: Vec<_> =
                        items.iter().filter(|item| is_compaction(item)).collect();
                    let [summary] = summaries.as_slice() else {
                        return Err(service::protocol_error(format!(
                            "压缩完成事件应包含一个压缩项，实际收到 {} 个",
                            summaries.len()
                        )));
                    };
                    if summary["encrypted_content"]
                        .as_str()
                        .is_none_or(|content| content.trim().is_empty())
                    {
                        return Err(service::protocol_error("压缩项缺少有效的加密内容"));
                    }
                    return Ok(Some(std::mem::take(&mut items)));
                }
                _ => {}
            }
            Ok(None)
        })
        .await
    }
}
fn is_compaction(item: &Value) -> bool {
    matches!(
        item["type"].as_str(),
        Some("compaction" | "compaction_summary")
    )
}

fn retained(item: &Value) -> bool {
    is_compaction(item) || item["type"] == "reasoning_deadline"
}
