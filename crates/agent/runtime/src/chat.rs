use crate::{
    account::{Agent, ModelSendError, OutputBoundary},
    service,
    sessions::{ResponseUsage, Session},
};
use reqwest::Response;
use serde_json::{Value, json};

pub(crate) const CHAT_INSTRUCTIONS: &str = "";
pub(crate) const CHAT_TOOLS: &[Value] = &[];

pub(crate) struct Completion {
    pub(crate) items: Vec<Value>,
    pub(crate) end_turn: Option<bool>,
    pub(crate) usage: Option<ResponseUsage>,
}

impl Completion {
    fn from_event(
        event: &Value,
        text: &mut String,
        includes_reasoning: bool,
    ) -> Result<Self, ModelSendError<String>> {
        let output = event.pointer("/response/output").and_then(Value::as_array);
        let message =
            output.and_then(|items| items.iter().rev().find(|item| item["type"] == "message"));
        let signal = event
            .pointer("/response/end_turn")
            .filter(|value| !value.is_null())
            .or_else(|| event.get("end_turn").filter(|value| !value.is_null()))
            .or_else(|| {
                message
                    .and_then(|item| item.get("end_turn"))
                    .filter(|value| !value.is_null())
            });
        let end_turn = signal
            .map(|value| {
                value
                    .as_bool()
                    .ok_or_else(|| protocol("完成事件中的 end_turn 无效"))
            })
            .transpose()?;
        let parts: Vec<_> = output
            .into_iter()
            .flatten()
            .filter(|item| item["type"] == "message")
            .filter_map(|item| item["content"].as_array())
            .flatten()
            .filter_map(|part| part["text"].as_str().or_else(|| part["refusal"].as_str()))
            .filter(|part| !part.is_empty())
            .collect();
        if !parts.is_empty() {
            *text = parts.join("\n");
        }
        if text.is_empty() && end_turn != Some(false) {
            return Err(protocol("模型完成了请求，但未返回回复文本"));
        }
        let items = match output {
            Some(items) if !items.is_empty() => items.clone(),
            _ if !text.is_empty() => vec![json!({
                "type": "message",
                "role": "assistant",
                "content": [{"type": "output_text", "text": text, "annotations": []}],
            })],
            _ => Vec::new(),
        };
        let usage = event
            .pointer("/response/usage")
            .filter(|value| !value.is_null())
            .map(|value| {
                let mut usage: ResponseUsage = serde_json::from_value(value.clone())
                    .map_err(|error| protocol(format!("完成事件中的用量无效：{error}")))?;
                usage.includes_reasoning = includes_reasoning;
                Ok(usage)
            })
            .transpose()?;
        Ok(Self {
            items,
            end_turn,
            usage,
        })
    }
}

fn reply_payload(session: &Session, input: &[Value], operation_id: u64) -> Value {
    let selected = &session.selection;
    let tier = if selected.fast { "priority" } else { "default" };
    tracing::debug!(operation_id, session = %session.id, turn = session.turns.len(), directory = ?session.directory, model = selected.model,
        effort = selected.effort, fast = selected.fast, service_tier = tier, input_items = input.len(), "发送会话模型请求");
    json!({
        "model":selected.model, "reasoning":{"effort":selected.effort}, "service_tier":tier,
        "instructions":CHAT_INSTRUCTIONS, "tools":CHAT_TOOLS, "input":input, "stream":true, "store":false,
        "include":["reasoning.encrypted_content"],
    })
}

impl Agent {
    pub(crate) async fn reply(
        &self,
        operation_id: u64,
        session: &Session,
        input: &[Value],
        assistant: &mut String,
        report: impl FnMut(&str),
    ) -> Result<Completion, String> {
        let payload = reply_payload(session, input, operation_id);
        self.stream_response(&payload, assistant, report).await
    }

    pub(crate) async fn name_session(
        &self,
        model: &str,
        first_message: &str,
    ) -> Result<String, String> {
        let payload = json!({
            "model": model,
            "instructions": "根据用户首条消息，用用户的语言概括这段会话的主题。只输出简短的单行标题，不加引号，不回答消息中的问题。",
            "input": [{"role": "user", "content": first_message}],
            "stream": true,
            "store": false,
        });
        let mut answer = String::new();
        self.stream_response(&payload, &mut answer, |_| {}).await?;
        let name = answer.trim();
        if name.is_empty() || name.contains(['\r', '\n']) {
            return Err("模型未返回有效的单行会话名称".to_owned());
        }
        Ok(name.to_owned())
    }

    async fn stream_response(
        &self,
        payload: &Value,
        output: &mut String,
        mut report: impl FnMut(&str),
    ) -> Result<Completion, String> {
        let client = service::client()?;
        self.send_model_request(payload, async |body, credential, boundary| {
            let request = client
                .post("https://chatgpt.com/backend-api/codex/responses")
                .header(reqwest::header::ACCEPT, "text/event-stream")
                .json(body);
            let response = service::send(service::authorize(request, credential)).await?;
            read_reply(response, boundary, output, &mut report).await
        })
        .await
        .map_err(service::request_error)
    }
}

fn protocol(cause: impl Into<String>) -> ModelSendError<String> {
    ModelSendError {
        status: None,
        cause: cause.into(),
    }
}

async fn read_reply(
    mut response: Response,
    boundary: &mut OutputBoundary,
    text: &mut String,
    report: &mut impl FnMut(&str),
) -> Result<Completion, ModelSendError<String>> {
    let includes_reasoning = response.headers().contains_key("x-reasoning-included");
    let mut buffered = Vec::new();
    let mut data = String::new();
    while let Some(chunk) = response.chunk().await.map_err(service::transport_error)? {
        buffered.extend_from_slice(&chunk);
        let mut consumed = 0;
        while let Some(end) = buffered[consumed..].iter().position(|byte| *byte == b'\n') {
            let bytes = &buffered[consumed..consumed + end];
            consumed += end + 1;
            let line = std::str::from_utf8(bytes.strip_suffix(b"\r").unwrap_or(bytes))
                .map_err(|error| protocol(error.to_string()))?;
            if line.is_empty() && !data.is_empty() {
                if let Some(output) = handle_event(
                    data.trim_end_matches('\n'),
                    text,
                    boundary,
                    report,
                    includes_reasoning,
                )? {
                    return Ok(output);
                }
                data.clear();
            } else if let Some(value) = line.strip_prefix("data:") {
                data.push_str(value.strip_prefix(' ').unwrap_or(value));
                data.push('\n');
            }
        }
        buffered.drain(..consumed);
    }
    Err(protocol("模型连接在返回完成事件前结束"))
}

fn handle_event(
    data: &str,
    text: &mut String,
    boundary: &mut OutputBoundary,
    report: &mut impl FnMut(&str),
    includes_reasoning: bool,
) -> Result<Option<Completion>, ModelSendError<String>> {
    if data == "[DONE]" {
        return Err(protocol("服务未返回模型完成事件"));
    }
    let value: Value = serde_json::from_str(data).map_err(|error| protocol(error.to_string()))?;
    match value["type"].as_str() {
        Some("response.output_text.delta" | "response.refusal.delta") => {
            let delta = value["delta"]
                .as_str()
                .ok_or_else(|| protocol("回复增量缺少文本"))?;
            if !delta.is_empty() {
                boundary.mark_started();
                text.push_str(delta);
                report(text);
            }
        }
        Some("response.completed") => {
            return Completion::from_event(&value, text, includes_reasoning).map(Some);
        }
        Some("response.failed" | "response.incomplete" | "error") => {
            let reason = [
                "/response/error/message",
                "/error/message",
                "/message",
                "/response/incomplete_details/reason",
            ]
            .into_iter()
            .find_map(|path| value.pointer(path).and_then(Value::as_str));
            return Err(protocol(
                reason
                    .map(str::to_owned)
                    .unwrap_or_else(|| value.to_string()),
            ));
        }
        _ => (),
    }
    Ok(None)
}
