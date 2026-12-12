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
    ) -> Result<Value, String> {
        if channel == ChatChannel::Api {
            return Err("API 渠道尚未接入上下文压缩。".to_owned());
        }
        let mut items = context.items.to_vec();
        items.push(json!({"type": "compaction_trigger"}));
        let mut payload = request_payload(
            self,
            selection,
            RequestInput {
                items: &items,
                ..context
            },
        );
        payload["parallel_tool_calls"] = json!(true);
        payload["tool_choice"] = json!("auto");
        self.stream_request(channel, &payload, None, true, CompactionReader)
            .await
    }
}

struct CompactionReader;

impl ResponseReader for CompactionReader {
    type Output = Value;

    async fn read(
        &mut self,
        response: &mut Response,
        boundary: &mut OutputBoundary,
        _: RequestSource,
        _: bool,
    ) -> Result<Value, service::SendError> {
        let mut items = Vec::new();
        service::read_events(response, |mut event| {
            match event["type"].as_str() {
                Some("response.output_item.done") if is_compaction(&event["item"]) => {
                    boundary.mark_started();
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
}
fn is_compaction(item: &Value) -> bool {
    matches!(
        item["type"].as_str(),
        Some("compaction" | "compaction_summary")
    )
}
