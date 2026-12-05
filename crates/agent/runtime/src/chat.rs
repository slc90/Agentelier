use crate::{
    account::{Agent, ModelSendError, OutputBoundary},
    service,
    sessions::{HistoryMessage, ResponseResult, Session},
};
use reqwest::Response;
use serde_json::{Value, json};
use std::sync::Arc;

fn reply_payload(session: &Session, operation_id: u64) -> Value {
    let selected = &session.selection;
    let tier = if selected.fast { "priority" } else { "default" };
    let mut input = Vec::new();
    for entry in session.turns.iter().flat_map(|turn| &turn.messages) {
        match entry {
            HistoryMessage::User(user) => input.push(json!({"role":"user","content":user.text})),
            HistoryMessage::Assistant(reply) => {
                if let ResponseResult::Completed(items) = &reply.result {
                    input.extend(items.iter().cloned());
                }
            }
        }
    }
    tracing::debug!(operation_id, session = %session.id, turn = session.turns.len(), directory = ?session.directory, model = selected.model,
        effort = selected.effort, fast = selected.fast, service_tier = tier, "发送会话模型请求");
    json!({
        "model":selected.model, "reasoning":{"effort":selected.effort}, "service_tier":tier,
        "instructions":"", "input":input, "stream":true, "store":false,
        "include":["reasoning.encrypted_content"],
    })
}

impl Agent {
    pub(crate) async fn reply(
        &self,
        operation_id: u64,
        session: Arc<Session>,
        assistant: &mut String,
        report: impl FnMut(&str),
    ) -> Result<Vec<Value>, String> {
        let payload = reply_payload(&session, operation_id);
        drop(session);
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
    ) -> Result<Vec<Value>, String> {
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
) -> Result<Vec<Value>, ModelSendError<String>> {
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
                if let Some(output) =
                    handle_event(data.trim_end_matches('\n'), text, boundary, report)?
                {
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
) -> Result<Option<Vec<Value>>, ModelSendError<String>> {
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
            let mut parts = Vec::new();
            if let Some(items) = value.pointer("/response/output").and_then(Value::as_array) {
                parts.extend(
                    items
                        .iter()
                        .filter(|item| item["type"] == "message")
                        .filter_map(|item| item["content"].as_array())
                        .flatten()
                        .filter_map(|part| {
                            part["text"].as_str().or_else(|| part["refusal"].as_str())
                        }),
                );
            }
            if !parts.is_empty() {
                let final_text = parts.join("\n");
                if final_text.is_empty() {
                    return Err(protocol("模型完成事件中的回复正文为空"));
                }
                *text = final_text;
            }
            if text.is_empty() {
                return Err(protocol("模型完成了请求，但未返回回复文本"));
            }
            let output = value.pointer("/response/output").and_then(Value::as_array);
            let items = output
                .filter(|items| !items.is_empty())
                .cloned()
                .unwrap_or_else(|| vec![json!({"role":"assistant","content":text})]);
            return Ok(Some(items));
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
