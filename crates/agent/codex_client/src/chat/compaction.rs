use super::{RequestInput, request_payload};
use crate::{client::CodexClient, service};
use agentelier_agent_account::ModelSendError;
use agentelier_agent_models::ModelSelection;
use reqwest::Response;
use serde_json::{Value, json};

impl CodexClient {
    pub async fn compact(
        &self,
        selection: &ModelSelection,
        context: RequestInput<'_>,
    ) -> Result<Value, String> {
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
        let client = service::client()?;
        self.account
            .send_model_request(&payload, async |body, credential, _| {
                let response = service::send_responses(&client, body, credential).await?;
                read_compaction(response).await
            })
            .await
            .map_err(service::request_error)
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
