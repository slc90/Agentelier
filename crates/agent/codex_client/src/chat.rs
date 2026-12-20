use crate::{
    client::CodexClient,
    service::{self, RequestFailure, SendError, protocol_error as protocol},
};
use agentelier_agent_account::{AccountBinding, ModelRequestError, OutputBoundary};
use agentelier_agent_models::{
    AssistantMessage, ChatChannel, ModelSelection, PrefixLayout, ResponseUsage, file_input,
};
use reqwest::Response;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{
    Value, json,
    value::{RawValue, to_raw_value},
};
use std::{borrow::Cow, collections::BTreeMap, time::Duration};

mod compaction;
mod image_retry;
pub(crate) mod prefix;
pub(crate) mod socket;

use image_retry::ResponseBody;
use socket::{Authorization, ReplyTurn};

const FIRST_CONNECTION_RETRY: Duration = Duration::from_secs(5);
const MAX_CONNECTION_RETRY_DELAY: Duration = Duration::from_secs(60);
const FIRST_STREAM_RETRY: Duration = Duration::from_secs(1);
const MAX_STREAM_RETRIES: u32 = 5;
const COMPLETED_REPLY_DRAIN_TIMEOUT: Duration = Duration::from_secs(1);

pub enum ReplyProgress<'a> {
    Reconnecting {
        output: &'a ReplyOutput,
        notice: String,
    },
    Restarted,
    Text {
        output: &'a ReplyOutput,
        appended: Option<&'a str>,
    },
    Arguments {
        output: &'a ReplyOutput,
        args: ArgumentDelta<'a>,
    },
}

pub struct ArgumentDelta<'a> {
    pub call: &'a Value,
    pub delta: &'a str,
    delivered: &'a mut bool,
}

impl ArgumentDelta<'_> {
    pub fn mark_delivered(self) {
        *self.delivered = true;
    }
}

struct ReplyRetry {
    connection_delay: Duration,
    connection_retries: u64,
    stream_retries: u32,
}

impl ReplyRetry {
    fn next_delay(&mut self, failure: &RequestFailure) -> Option<Duration> {
        match failure {
            RequestFailure::Connection(_) => {
                self.connection_retries += 1;
                let delay = self.connection_delay;
                self.connection_delay = (delay * 2).min(MAX_CONNECTION_RETRY_DELAY);
                Some(delay)
            }
            RequestFailure::Interrupted(_) | RequestFailure::Transient { .. }
                if self.stream_retries < MAX_STREAM_RETRIES =>
            {
                let delay = FIRST_STREAM_RETRY * 2_u32.pow(self.stream_retries);
                self.stream_retries += 1;
                match failure {
                    RequestFailure::Transient {
                        retry_after: Some(wait),
                        ..
                    } => Some(delay.max(*wait)),
                    _ => Some(delay),
                }
            }
            RequestFailure::Interrupted(_)
            | RequestFailure::Transient { .. }
            | RequestFailure::ContextLengthExceeded
            | RequestFailure::Other(_) => None,
        }
    }
}

pub enum ReplyError {
    ContextLengthExceeded,
    Other(String),
}

impl From<String> for ReplyError {
    fn from(message: String) -> Self {
        Self::Other(message)
    }
}

impl std::fmt::Display for ReplyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ContextLengthExceeded => {
                f.write_str(RequestFailure::ContextLengthExceeded.message())
            }
            Self::Other(message) => f.write_str(message),
        }
    }
}

#[derive(Default)]
pub struct ReplyOutput {
    awaiting_input: bool,
    items: BTreeMap<usize, Value>,
    open_calls: BTreeMap<usize, Value>,
    messages: BTreeMap<usize, StreamedMessage>,
}

struct StreamedMessage {
    message: AssistantMessage,
    parts: BTreeMap<usize, String>,
}

impl ReplyOutput {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty() && self.open_calls.is_empty() && self.messages.is_empty()
    }

    pub fn awaiting_input(awaiting_input: bool) -> Self {
        Self {
            awaiting_input,
            ..Self::default()
        }
    }

    fn message(&mut self, index: usize) -> &mut StreamedMessage {
        self.messages
            .entry(index)
            .or_insert_with(|| StreamedMessage {
                message: AssistantMessage {
                    output_index: Some(index),
                    phase: None,
                    text: String::new(),
                },
                parts: BTreeMap::new(),
            })
    }

    pub fn messages(&self) -> impl DoubleEndedIterator<Item = &AssistantMessage> {
        self.messages.values().map(|entry| &entry.message)
    }

    pub fn function_calls(&self) -> impl Iterator<Item = &Value> {
        self.items
            .values()
            .filter(|item| item["type"] == "function_call")
            .chain(self.open_calls.values())
    }

    pub fn into_indexed_items(self) -> impl Iterator<Item = (usize, Value)> {
        self.items.into_iter()
    }

    pub fn text(&self) -> String {
        self.messages()
            .map(|message| message.text.as_str())
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[derive(Clone, Copy)]
pub enum RequestSource {
    Codex(AccountBinding),
    Api,
}

#[derive(Clone, Copy, Default)]
struct CacheUsage {
    input: Option<u64>,
    cached: Option<u64>,
    written: Option<u64>,
    image: Option<bool>,
}

#[derive(Clone, Copy, Serialize)]
struct ImageSettings {
    context_compression: &'static str,
}

impl CacheUsage {
    fn read(response: &Value) -> Self {
        let usage = &response["usage"];
        let details = &usage["input_tokens_details"];
        Self {
            input: usage["input_tokens"].as_u64(),
            cached: details["cached_tokens"].as_u64(),
            written: details["cache_write_tokens"].as_u64(),
            image: match response["image"]["context_compression"].as_str() {
                Some("enabled") => Some(true),
                Some("disabled") => Some(false),
                _ => None,
            },
        }
    }
}

pub struct Completion {
    cache: CacheUsage,
    pub prefix_layout: Option<Box<PrefixLayout>>,
    pub limited_views: bool,
    pub source: RequestSource,
    pub items: Vec<Value>,
    pub end_turn: Option<bool>,
    pub usage: Option<ResponseUsage>,
}

impl Completion {
    fn from_event(
        event: &Value,
        streamed: &mut ReplyOutput,
        includes_reasoning: bool,
        source: RequestSource,
    ) -> Result<Self, SendError> {
        let final_output = event
            .pointer("/response/output")
            .and_then(Value::as_array)
            .filter(|items| !items.is_empty());
        let output: BTreeMap<_, _> = final_output.map_or_else(
            || streamed.items.clone(),
            |items| items.iter().cloned().enumerate().collect(),
        );
        let unfinished = |item: &Value| {
            item["status"]
                .as_str()
                .is_some_and(|status| status != "completed")
        };
        if unfinished(&event["response"])
            || output
                .values()
                .any(|item| item["type"] == "message" && unfinished(item))
        {
            return Err(protocol("模型完成事件中仍有未完成的回复"));
        }
        for (&index, item) in &streamed.items {
            if item["type"] == "function_call"
                && !output.get(&index).is_some_and(|final_item| {
                    [
                        "type",
                        "id",
                        "call_id",
                        "name",
                        "arguments",
                        "async",
                        "namespace",
                    ]
                    .iter()
                    .all(|field| final_item.get(field) == item.get(field))
                })
            {
                return Err(protocol("完整模型响应中的工具调用与已收到的调用不一致"));
            }
        }
        let message = output.values().rev().find(|item| item["type"] == "message");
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
        let usage = event
            .pointer("/response/usage")
            .filter(|value| !value.is_null())
            .map(|value| {
                let mut usage: ResponseUsage = serde_json::from_value(value.clone())
                    .map_err(|error| protocol(format!("完成事件中的用量无效：{error}")))?;
                usage.includes_reasoning = includes_reasoning;
                usage.cached_input_tokens = value
                    .pointer("/input_tokens_details/cached_tokens")
                    .and_then(Value::as_u64);
                Ok(usage)
            })
            .transpose()?;
        let messages: BTreeMap<_, _> = output
            .iter()
            .filter_map(|(&index, item)| {
                let mut message = AssistantMessage::from_output(index, item)?;
                if let Some(previous) = streamed.messages.get(&index) {
                    message.phase = message.phase.or(previous.message.phase);
                }
                Some((
                    index,
                    StreamedMessage {
                        message,
                        parts: BTreeMap::new(),
                    },
                ))
            })
            .collect();
        let items: Vec<_> = if output.is_empty() {
            streamed.messages().filter(|message| !message.text.is_empty()).map(|message| {
                let mut item = json!({
                    "type": "message",
                    "role": "assistant",
                    "content": [{"type": "output_text", "text": message.text, "annotations": []}],
                });
                if let Some(phase) = message.phase {
                    item["phase"] = json!(phase);
                }
                item
            }).collect()
        } else {
            output.into_values().collect()
        };
        let has_final_text = messages
            .values()
            .any(|entry| !entry.message.text.is_empty());
        let has_calls = items.iter().any(|item| item["type"] == "function_call");
        if !has_final_text
            && !has_calls
            && (final_output.is_some()
                || streamed.messages().all(|message| message.text.is_empty()))
            && !streamed.awaiting_input
            && end_turn != Some(false)
        {
            return Err(protocol("模型完成了请求，但未返回回复文本"));
        }
        if final_output.is_some() || has_final_text {
            streamed.messages = messages;
        }
        Ok(Self {
            cache: CacheUsage::read(&event["response"]),
            prefix_layout: None,
            limited_views: false,
            source,
            items,
            end_turn,
            usage,
        })
    }
}

pub struct RequestTools {
    base: Box<RawValue>,
    base_count: usize,
    additional: Vec<AdditionalTool>,
}

struct AdditionalTool {
    name: String,
    encoded: Box<RawValue>,
    persistent: bool,
}

impl RequestTools {
    pub fn new(
        declarations: &[Value],
        base_count: usize,
        persistent: impl Fn(&str) -> bool,
    ) -> Self {
        let (base, additional) = declarations.split_at(base_count);
        let encode = |result: serde_json::Result<Box<RawValue>>| {
            result.unwrap_or_else(|error| panic!("Cannot encode tool declaration: {error}"))
        };
        Self {
            base: encode(to_raw_value(base)),
            base_count,
            additional: additional
                .iter()
                .map(|tool| AdditionalTool {
                    name: tool["name"]
                        .as_str()
                        .unwrap_or_else(|| panic!("Missing additional tool name"))
                        .to_owned(),
                    encoded: encode(to_raw_value(tool)),
                    persistent: tool["name"].as_str().is_some_and(&persistent),
                })
                .collect(),
        }
    }

    pub fn declaration_bytes(&self) -> usize {
        if self.base_count == 0 && self.additional.is_empty() {
            return 0;
        }
        // The budget counts a single array, even when tools move into input items.
        let commas = self
            .additional
            .len()
            .saturating_sub(usize::from(self.base_count == 0));
        self.base.get().len()
            + commas
            + self
                .additional
                .iter()
                .map(|tool| tool.encoded.get().len())
                .sum::<usize>()
    }
}

pub struct RequestInput<'a> {
    pub prefix_layout: Option<&'a PrefixLayout>,
    pub previous_tool_layout: Option<&'a PrefixLayout>,
    pub developer_message: &'a str,
    pub task_progress: Option<&'a str>,
    pub tools: &'a RequestTools,
    pub task_instructions: &'a [String],
    pub skill_index: &'a [String],
    pub items: &'a [Value],
    pub memory_summary: Option<&'a [String]>,
    pub tool_output_overrides: Option<&'a std::collections::BTreeMap<usize, Value>>,
}

#[derive(Clone, Serialize)]
#[serde(untagged)]
enum InputItem<'a> {
    Model(Cow<'a, Value>),
    AdditionalTools {
        role: &'static str,
        tools: Vec<&'a RawValue>,
        #[serde(rename = "type")]
        kind: &'static str,
    },
}

#[derive(Clone, Serialize)]
struct RequestPayload<'a> {
    #[serde(flatten)]
    settings: ReplySettings<'a>,
    input: Vec<InputItem<'a>>,
    stream: bool,
    #[serde(skip)]
    limited_views: bool,
    #[serde(skip)]
    image_rejected: bool,
}

#[derive(Clone, Serialize)]
struct Reasoning {
    effort: String,
}

#[derive(Clone, Serialize)]
struct ReplySettings<'a> {
    model: &'a str,
    reasoning: Reasoning,
    #[serde(skip_serializing_if = "Option::is_none")]
    image: Option<ImageSettings>,
    parallel_tool_calls: bool,
    tool_choice: &'static str,
    service_tier: &'static str,
    tools: &'a RawValue,
    store: bool,
    include: [&'static str; 1],
    #[serde(skip_serializing_if = "Option::is_none")]
    prompt_cache_key: Option<&'a str>,
}

fn developer(text: &str) -> Value {
    json!({
        "type": "message",
        "role": "developer",
        "content": [{"type": "input_text", "text": text}],
    })
}

fn request_payload<'a>(
    client: &CodexClient,
    channel: ChatChannel,
    selected: &'a ModelSelection,
    input: &RequestInput<'a>,
) -> RequestPayload<'a> {
    assert!(
        channel.supports(selected),
        "Unsupported effort {} on {channel:?}",
        selected.effort
    );
    let mut items = Vec::with_capacity(input.items.len() + 2);
    items.push(Cow::Owned(developer(input.developer_message)));
    items.extend(input.items.iter().enumerate().map(|(index, item)| {
        Cow::Borrowed(
            input
                .tool_output_overrides
                .and_then(|overrides| overrides.get(&index))
                .unwrap_or(item),
        )
    }));
    let mut document_budget = file_input::MAX_BYTES;
    let mut remaining = if selected.supports_audio_input() {
        file_input::MAX_AUDIO_URL_BYTES
    } else {
        0
    };
    for item in items.iter_mut().rev() {
        if item["role"] != "user" {
            continue;
        }
        let Some(parts) = item["content"].as_array() else {
            continue;
        };
        for index in (0..parts.len()).rev() {
            if let Some(data) = item["content"][index]["file_data"].as_str() {
                let bytes = file_input::decoded_bytes(data);
                if bytes > document_budget || bytes >= file_input::MAX_BYTES {
                    let filename = item["content"][index]["filename"]
                        .as_str()
                        .unwrap_or_else(|| panic!("Missing inline document filename"));
                    let omitted =
                        format!("[Earlier file omitted for the request size limit: {filename}]");
                    item.to_mut()["content"][index] = json!({"type":"input_text","text":omitted});
                } else {
                    document_budget -= bytes;
                }
            }
            if let Some(url) = item["content"][index]["audio_url"].as_str() {
                if url.len() > remaining {
                    item.to_mut()["content"][index] = json!({"type":"input_text","text":"[Earlier audio omitted for model or audio budget.]"});
                } else {
                    remaining -= url.len();
                }
            }
        }
    }
    RequestPayload {
        settings: ReplySettings {
            model: &selected.model,
            image: None,
            parallel_tool_calls: true,
            tool_choice: "auto",
            reasoning: Reasoning {
                effort: client.inference_effort(selected),
            },
            service_tier: if selected.fast { "priority" } else { "default" },
            tools: &input.tools.base,
            store: false,
            include: ["reasoning.encrypted_content"],
            prompt_cache_key: None,
        },
        input: items.into_iter().map(InputItem::Model).collect(),
        stream: true,
        limited_views: false,
        image_rejected: false,
    }
}

impl CodexClient {
    pub async fn json_task<T: DeserializeOwned>(
        &self,
        selection: &ModelSelection,
        instructions: &str,
        input: &Value,
    ) -> Result<T, String> {
        self.bound_json_task(None, selection, instructions, input)
            .await
    }

    pub async fn bound_json_task<T: DeserializeOwned>(
        &self,
        binding: Option<AccountBinding>,
        selection: &ModelSelection,
        instructions: &str,
        input: &Value,
    ) -> Result<T, String> {
        let items = [json!({
            "type":"message", "role":"user",
            "content":[{"type":"input_text", "text":input.to_string()}],
        })];
        let request = RequestInput {
            prefix_layout: None,
            previous_tool_layout: None,
            developer_message: instructions,
            task_progress: None,
            tools: &RequestTools::new(&[], 0, |_| false),
            task_instructions: &[],
            skill_index: &[],
            items: &items,
            memory_summary: None,
            tool_output_overrides: None,
        };
        let mut output = ReplyOutput::default();
        let payload = request_payload(self, ChatChannel::Codex, selection, &request);
        self.stream_response(ChatChannel::Codex, &payload, binding, &mut output, None)
            .await?;
        let text = output.text();
        let text = text.trim();
        let document = text
            .strip_prefix("```json")
            .and_then(|text| text.strip_suffix("```"))
            .unwrap_or(text);
        serde_json::from_str(document).map_err(|error| format!("模型未返回有效的 JSON：{error}"))
    }
    pub async fn reply(
        &self,
        channel: ChatChannel,
        selected: &ModelSelection,
        turn: &ReplyTurn,
        input: RequestInput<'_>,
        output: &mut ReplyOutput,
        mut report: impl FnMut(ReplyProgress<'_>) + Send,
    ) -> Result<Completion, ReplyError> {
        let preparing = std::time::Instant::now();
        let session_id = turn.session.as_str();
        let previous = self.prefixes.previous(session_id);
        let mut payload = request_payload(self, channel, selected, &input);
        payload.settings.prompt_cache_key = Some(session_id);
        let mut signature =
            prefix::Snapshot::prepare(&mut payload, &input, channel, selected, false);
        if previous.is_none()
            && let Some(layout) = input.prefix_layout
        {
            tracing::debug!(
                session = session_id,
                previous_items = layout.items,
                matched = signature.matches_layout(layout),
                positions = layout.positions.len(),
                "已核对恢复会话的完整请求前缀"
            );
        }
        tracing::debug!(session = session_id, model = %selected.model, tools = input.tools.base_count,
            additional_tools = input.tools.additional.len(), input_items = payload.input.len(),
            prepare_us = preparing.elapsed().as_micros(), "已准备模型请求与前缀指纹");

        let (mut completion, reduced) = self
            .stream_request(
                channel,
                &payload,
                Some(turn),
                None,
                true,
                ReplyReader {
                    output,
                    report: Some(&mut report),
                    delivered: false,
                    chat: Some((&payload, &signature, turn)),
                },
            )
            .await?;
        if let Some(reduced) = reduced {
            completion.limited_views = reduced.limited_views;
            signature.replace_input(&reduced);
        }
        signature.report(
            session_id,
            previous.as_deref(),
            input.prefix_layout,
            completion.cache,
            "reply",
        );
        signature.append(&completion.items);
        completion.prefix_layout = Some(Box::new(signature.layout()));
        self.prefixes.remember(session_id, signature);
        Ok(completion)
    }

    pub async fn name_session(
        &self,
        channel: ChatChannel,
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
        let mut output = ReplyOutput::default();
        self.stream_response(channel, &payload, None, &mut output, None)
            .await?;
        let text = output.text();
        let name = text.trim();
        if name.is_empty() || name.contains(['\r', '\n']) {
            return Err("模型未返回有效的单行会话名称".to_owned());
        }
        Ok(name.to_owned())
    }

    pub(super) async fn stream_response(
        &self,
        channel: ChatChannel,
        payload: &impl ResponseBody,
        binding: Option<AccountBinding>,
        output: &mut ReplyOutput,
        report: Option<&mut (dyn FnMut(ReplyProgress<'_>) + Send)>,
    ) -> Result<Completion, String> {
        let recover = report.is_some();
        self.stream_request(
            channel,
            payload,
            None,
            binding,
            recover,
            ReplyReader {
                output,
                report,
                delivered: false,
                chat: None,
            },
        )
        .await
        .map(|(output, _)| output)
        .map_err(|error| error.to_string())
    }

    async fn stream_request<R: ResponseReader, P: ResponseBody>(
        &self,
        channel: ChatChannel,
        payload: &P,
        turn: Option<&ReplyTurn>,
        mut binding: Option<AccountBinding>,
        recover: bool,
        mut reader: R,
    ) -> Result<(R::Output, Option<P>), ReplyError> {
        let client = self.reply_client().await?;
        let session_id = turn.map(|t| t.session.as_str());
        // The HTTP fallback is the only path that needs a second encoding of the full history.
        let mut request = None;
        let mut retry_body: Option<P> = None;
        let api_key = match channel {
            ChatChannel::Codex => None,
            ChatChannel::Api => Some(self.api_key().await?),
        };
        let mut retry = ReplyRetry {
            connection_delay: FIRST_CONNECTION_RETRY,
            connection_retries: 0,
            stream_retries: 0,
        };
        let mut reconnecting = false;
        loop {
            let mut uploading = false;
            let mut attempt = async |auth: Authorization<'_>, boundary: &mut OutputBoundary| {
                if let Some(turn) = turn {
                    turn.bind(auth);
                }
                if !reconnecting && retry_body.is_none() {
                    match reader.try_socket(self, client, auth, boundary).await? {
                        socket::Outcome::Complete(result) => return Ok(result),
                        socket::Outcome::Http => {}
                        socket::Outcome::Disconnected => {
                            reader.reconnecting("连接中断 · 正在通过 HTTP 重新连接".to_owned());
                            reconnecting = true;
                        }
                    }
                }
                let request = request.get_or_insert_with(|| {
                    service::response_request(client, channel, payload, session_id)
                });
                uploading = true;
                let mut response = service::send_stream(request, |builder| {
                    socket::routed(auth.authorize(builder), turn)
                })
                .await?;
                if let Some(turn) = turn {
                    turn.capture(auth, response.headers().get(socket::TURN_STATE).cloned());
                }
                uploading = false;
                let source = auth.source();
                retry.connection_delay = FIRST_CONNECTION_RETRY;
                retry.connection_retries = 0;
                if reconnecting {
                    tracing::debug!("已重新打开模型响应流");
                }
                let completion = reader
                    .read(
                        &mut response,
                        boundary,
                        source,
                        std::mem::take(&mut reconnecting),
                    )
                    .await?;
                // HTTP/1.1 can reuse the connection once the response body reaches EOF.
                // The validated completion can be delivered while the transport drains.
                tokio::spawn(async move {
                    let drain = async { while let Ok(Some(_)) = response.chunk().await {} };
                    if tokio::time::timeout(COMPLETED_REPLY_DRAIN_TIMEOUT, drain)
                        .await
                        .is_err()
                    {
                        tracing::debug!("回复完成后等待响应体关闭超时");
                    }
                });
                Ok(completion)
            };
            let result = if let Some(key) = &api_key {
                let result = attempt(Authorization::Api(key), &mut OutputBoundary::default()).await;
                result.map_err(|mut error: SendError| {
                    if let RequestFailure::Connection(message)
                    | RequestFailure::Interrupted(message)
                    | RequestFailure::Transient { message, .. }
                    | RequestFailure::Other(message) = &mut error.cause
                    {
                        *message = format!("OpenAI API：{}", key.redact(message));
                    }
                    ModelRequestError::Send(error)
                })
            } else {
                self.account
                    .send_bound_model_request(binding, &(), async |_, credential, boundary| {
                        binding = Some(credential.binding());
                        attempt(Authorization::Codex(credential), boundary).await
                    })
                    .await
            };
            let error = match result {
                Ok(output) => return Ok((output, retry_body)),
                Err(ModelRequestError::Send(error)) => error,
                Err(error) => {
                    tracing::error!(
                        ?session_id,
                        ?channel,
                        recovery = matches!(error, ModelRequestError::Recovery { .. }),
                        "模型请求凭据获取或恢复失败"
                    );
                    return Err(service::request_error(error).into());
                }
            };
            let failure = match &error.cause {
                RequestFailure::ContextLengthExceeded => {
                    return Err(ReplyError::ContextLengthExceeded);
                }
                RequestFailure::Connection(_) => "connection",
                RequestFailure::Interrupted(_) => "interrupted",
                RequestFailure::Transient { .. } => "transient",
                RequestFailure::Other(_) => "request",
            };
            let can_retry = recover && reader.may_retry();
            let attempted = retry_body.as_ref().unwrap_or(payload);
            if can_retry
                && matches!(
                    error.status,
                    None | Some(
                        reqwest::StatusCode::BAD_REQUEST
                            | reqwest::StatusCode::UNPROCESSABLE_ENTITY
                    )
                )
                && let RequestFailure::Other(detail) = &error.cause
                && let Some(compatible) = attempted.without_rejected_image(detail)
            {
                request = Some(service::response_request(
                    client,
                    channel,
                    &compatible,
                    session_id,
                ));
                retry_body = Some(compatible);
                tracing::warn!(
                    ?session_id,
                    ?channel,
                    "服务端拒绝图片设置，改用默认图片处理重试"
                );
                continue;
            }
            let too_large = error.status == Some(reqwest::StatusCode::PAYLOAD_TOO_LARGE);
            if can_retry
                && uploading
                && (too_large
                    || (retry.stream_retries < MAX_STREAM_RETRIES
                        && matches!(error.cause, RequestFailure::Interrupted(_))))
                && let Some(reduced) = attempted.with_fewer_views()
            {
                request = Some(service::response_request(
                    client, channel, &reduced, session_id,
                ));
                retry_body = Some(reduced);
                tracing::warn!(
                    ?session_id,
                    ?channel,
                    ?failure,
                    ?too_large,
                    "全量上传失败，限制重传的历史看图"
                );
                if too_large {
                    continue;
                }
            }
            let Some(delay) = can_retry.then(|| retry.next_delay(&error.cause)).flatten() else {
                tracing::error!(?session_id, ?channel, failure, status = ?error.status, can_retry, stream_retries = retry.stream_retries, "模型请求失败，不再重试");
                return Err(service::request_error(ModelRequestError::Send(error)).into());
            };
            if !reconnecting {
                tracing::warn!(
                    ?session_id, ?channel, failure, status = ?error.status,
                    ?delay,
                    "模型连接中断，等待重试"
                );
                reconnecting = true;
            }
            let reason = match error.cause {
                RequestFailure::Connection(_) => {
                    format!("无法建立连接 · 第 {} 次重连", retry.connection_retries)
                }
                RequestFailure::Transient { .. } => format!(
                    "服务暂不可用 · 重试 {}/{MAX_STREAM_RETRIES}",
                    retry.stream_retries
                ),
                _ => format!(
                    "响应中断 · 重连 {}/{MAX_STREAM_RETRIES}",
                    retry.stream_retries
                ),
            };
            reader.reconnecting(format!(
                "{reason} · 等待 {} 秒",
                delay.as_millis().div_ceil(1000)
            ));
            tokio::time::sleep(delay).await;
            reader.reconnecting(format!("{reason} · 正在连接"));
        }
    }
}

trait ResponseReader {
    type Output;
    async fn try_socket(
        &mut self,
        _owner: &CodexClient,
        _client: &reqwest::Client,
        _auth: Authorization<'_>,
        _boundary: &mut OutputBoundary,
    ) -> Result<socket::Outcome<Self::Output>, SendError> {
        Ok(socket::Outcome::Http)
    }
    fn may_retry(&self) -> bool {
        true
    }
    fn reconnecting(&mut self, _notice: String) {}
    async fn read(
        &mut self,
        response: &mut Response,
        boundary: &mut OutputBoundary,
        source: RequestSource,
        reconnected: bool,
    ) -> Result<Self::Output, SendError>;
}

struct ReplyReader<'a, 'b> {
    delivered: bool,
    chat: Option<(&'a RequestPayload<'a>, &'a prefix::Snapshot, &'a ReplyTurn)>,
    output: &'a mut ReplyOutput,
    report: Option<&'b mut (dyn FnMut(ReplyProgress<'_>) + Send)>,
}

impl ResponseReader for ReplyReader<'_, '_> {
    type Output = Completion;

    fn may_retry(&self) -> bool {
        // A spoken opening cannot be rolled back when a stream reconnects.
        !self.delivered
    }

    async fn try_socket(
        &mut self,
        owner: &CodexClient,
        client: &reqwest::Client,
        auth: Authorization<'_>,
        boundary: &mut OutputBoundary,
    ) -> Result<socket::Outcome<Completion>, SendError> {
        let Some(chat) = self.chat else {
            return Ok(socket::Outcome::Http);
        };
        owner
            .sockets
            .reply(client, auth, chat, self, boundary)
            .await
    }

    fn reconnecting(&mut self, notice: String) {
        if let Some(report) = &mut self.report {
            report(ReplyProgress::Reconnecting {
                output: self.output,
                notice,
            });
        }
    }
    async fn read(
        &mut self,
        response: &mut Response,
        boundary: &mut OutputBoundary,
        source: RequestSource,
        reconnected: bool,
    ) -> Result<Completion, SendError> {
        *self.output = ReplyOutput::awaiting_input(self.output.awaiting_input);
        if reconnected && let Some(report) = &mut self.report {
            report(ReplyProgress::Restarted);
        }
        let includes_reasoning = response.headers().contains_key("x-reasoning-included");
        service::read_events(response, |event| {
            self.accept(event, boundary, source, includes_reasoning)
        })
        .await
    }
}

impl ReplyReader<'_, '_> {
    fn accept(
        &mut self,
        mut event: Value,
        boundary: &mut OutputBoundary,
        source: RequestSource,
        includes_reasoning: bool,
    ) -> Result<Option<Completion>, SendError> {
        let output = &mut *self.output;
        if event["type"] == "response.function_call_arguments.delta" {
            if !self.delivered
                && let Some(report) = &mut self.report
            {
                let index = event_index(&event, "output_index")?;
                if let Some(call) = output.open_calls.get(&index)
                    && let Some(delta) = event["delta"].as_str()
                {
                    report(ReplyProgress::Arguments {
                        output,
                        args: ArgumentDelta {
                            call,
                            delta,
                            delivered: &mut self.delivered,
                        },
                    });
                    if self.delivered {
                        boundary.mark_started();
                    }
                }
            }
            return Ok(None);
        }
        let report = &mut |output: &ReplyOutput, appended: Option<&str>| {
            if let Some(report) = &mut self.report {
                report(ReplyProgress::Text { output, appended });
            }
        };
        match event["type"].as_str() {
            Some("response.output_text.delta" | "response.refusal.delta") => {
                let delta = event["delta"]
                    .as_str()
                    .ok_or_else(|| protocol("回复增量缺少文本"))?;
                if !delta.is_empty() {
                    boundary.mark_started();
                    let index = event_index(&event, "output_index")?;
                    let part = event_index(&event, "content_index")?;
                    let last = output
                        .messages
                        .last_key_value()
                        .is_some_and(|(&i, _)| i == index);
                    let entry = output.message(index);
                    let append = entry.parts.last_key_value().is_none_or(|(&i, _)| i <= part);
                    let extend_visible = last && append && !entry.message.text.is_empty();
                    entry.parts.entry(part).or_default().push_str(delta);
                    if append {
                        entry.message.text.push_str(delta);
                    } else {
                        entry.message.text = entry.parts.values().map(String::as_str).collect();
                    }
                    report(output, extend_visible.then_some(delta));
                }
            }
            Some("response.output_item.added") if event["item"].is_object() => {
                if event["item"]["type"] == "function_call" {
                    let index = event_index(&event, "output_index")?;
                    output.open_calls.insert(index, event["item"].take());
                } else {
                    update_message(&event, output, report, false)?;
                }
            }
            Some("response.output_item.done") if event["item"].is_object() => {
                update_message(&event, output, report, true)?;
                if output.messages().any(|message| !message.text.is_empty()) {
                    boundary.mark_started();
                }
                let index = event_index(&event, "output_index")?;
                output.open_calls.remove(&index);
                output.items.insert(index, event["item"].take());
            }
            Some("response.completed") => {
                return Completion::from_event(&event, output, includes_reasoning, source)
                    .map(Some);
            }
            _ => {}
        }
        Ok(None)
    }
}

fn event_index(event: &Value, field: &str) -> Result<usize, SendError> {
    event[field]
        .as_u64()
        .and_then(|index| usize::try_from(index).ok())
        .ok_or_else(|| protocol(format!("回复事件缺少有效的 {field}")))
}

fn update_message(
    event: &Value,
    output: &mut ReplyOutput,
    report: &mut impl FnMut(&ReplyOutput, Option<&str>),
    done: bool,
) -> Result<(), SendError> {
    let index = event_index(event, "output_index")?;
    if let Some(message) = AssistantMessage::from_output(index, &event["item"]) {
        let entry = output.message(index);
        let previous_phase = entry.message.phase;
        entry.message.phase = message.phase.or(previous_phase);
        let replace_text = done && !message.text.is_empty() && entry.message.text != message.text;
        if replace_text {
            entry.message.text = message.text;
        }
        if replace_text || (entry.message.phase != previous_phase && !entry.message.text.is_empty())
        {
            report(output, None);
        }
    }
    Ok(())
}
