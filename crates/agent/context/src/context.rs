use agentelier_agent_models::ResponseUsage;
use agentelier_agent_session_store::{
    CollaborationContent, CollaborationInput, ContextEvent, ContextSource, HistoryMessage,
    MessageId, Reply, ReplyStatus, RequestDelivery, ResponseResult, Session, SessionStore, TaskId,
    ToolHistoryPosition, ToolOutput, ToolResult, TurnId, UserMessage, expect_execution,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    io::{self, Read},
    sync::Arc,
};

use crate::estimate::{self, SCREEN_WINDOW};
use crate::view_images;

pub const CHAT_DEVELOPER_MESSAGE: &str = include_str!("assistant.md");
const STOPPED_TURN_CONTEXT: &str =
    "<turn_aborted>\nThe user interrupted the previous turn on purpose.\n</turn_aborted>";
pub const SPEAK_TOOL: &str = "speak";
pub const COMPUTER_TOOL: &str = "computer_execute";
const SCREEN_RECEIPT: &str = "[Screenshot already seen. Capture again for current pixels.]";

pub fn repeats_speech(reply: &str, spoken: &str) -> bool {
    // Match complete sentences so a negation preceding the spoken text is never discarded.
    fn sentences(text: &str) -> Vec<&str> {
        text.split(['。', '！', '？', '!', '?', '\n'])
            .flat_map(|line| line.split(". "))
            .map(|sentence| sentence.trim().trim_end_matches('.').trim_end())
            .filter(|sentence| !sentence.is_empty())
            .collect()
    }
    let spoken = sentences(spoken);
    !spoken.is_empty()
        && sentences(reply)
            .windows(spoken.len())
            .any(|part| part == spoken)
}

#[derive(Default)]
pub struct EffectiveContext {
    items: Vec<Value>,
    // The first item can be synthetic while its wire representation remains a user message.
    first_item_is_project_instruction: bool,
    item_tokens: u64,
    reasoning_tokens: u64,
    reasoning_before_user: u64,
    baseline: Option<UsageBaseline>,
    tool_tokens: u64,
    memory_outputs: Vec<(usize, MemoryToolOutput)>,
    memory_summary: Arc<[String]>,
    memory_overrides: BTreeMap<usize, Value>,
    memory_tokens: u64,
    redacted_legacy_items: bool,
    recent_speech: Vec<usize>,
    recent_screens: Vec<usize>,
    recent_views: Vec<usize>,
    pending_views: Vec<(usize, Option<MessageId>)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MemoryTool {
    Inspect,
    Change,
}

impl MemoryTool {
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "memory_inspect" => Some(Self::Inspect),
            "memory_change" => Some(Self::Change),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Inspect => "memory_inspect",
            Self::Change => "memory_change",
        }
    }

    fn from_call(item: &Value) -> Option<Self> {
        if item["type"] != "function_call"
            || item["namespace"]
                .as_str()
                .is_some_and(|name| name != "functions")
        {
            return None;
        }
        Self::from_name(item["name"].as_str()?)
    }
}

pub struct MemoryToolOutput {
    pub tool: MemoryTool,
    pub turn: TurnId,
    pub result: Arc<ToolResult>,
}

struct UsageBaseline {
    usage: ResponseUsage,
    covered_tokens: u64,
    tool_tokens: u64,
    covered_reasoning: u64,
    temporary_instruction_tokens: u64,
}

pub struct ContextUsage {
    pub current: u64,
    pub projected: u64,
    pub pending_user_tokens: u64,
}

impl EffectiveContext {
    pub fn load(store: &SessionStore, session: &Session) -> Self {
        let mut context = store.restore_context(
            session,
            |source| match source {
                ContextSource::History(session) => Self::restore(store, session),
                ContextSource::Checkpoint {
                    items,
                    project_instructions_initialized,
                } => {
                    let mut context = Self::from_items(items);
                    context.bind_checkpoint_memory(session);
                    if project_instructions_initialized {
                        context.restore_project_instructions(session);
                    }
                    context
                }
            },
            |context, event| context.apply_event(store, session, event),
        );
        context.prepare_views();
        context
    }

    pub fn replay_after_compaction(
        &mut self,
        store: &SessionStore,
        covered: &Session,
        session: &Session,
    ) {
        store.replay_after_compaction(covered, session, |event| {
            self.apply_event(store, session, event);
        });
        self.prepare_views();
    }

    fn apply_event(&mut self, store: &SessionStore, session: &Session, event: ContextEvent<'_>) {
        match event {
            ContextEvent::ProjectInstructionsInitialized => {
                self.restore_project_instructions(session)
            }
            ContextEvent::Message(message) => self.append([message]),
            ContextEvent::ToolOutput(output) => self.record_tool_output(store, session, output),
            ContextEvent::TurnStopped => self.record_stop(),
        }
    }

    fn restore(store: &SessionStore, session: &Session) -> Self {
        let mut context = Self::default();
        let mut outputs = session.tool_outputs().iter().peekable();
        let mut append_outputs = |context: &mut Self, position| {
            while let Some(output) = outputs.next_if(|output| output.after == position) {
                context.record_tool_output(store, session, output);
            }
        };
        // Earlier reply usage predates project instructions in a legacy session.
        for (index, turn) in session.turns.iter().enumerate() {
            if index == session.project_instructions_after_turns() {
                context.restore_project_instructions(session);
            }
            append_outputs(&mut context, ToolHistoryPosition::TurnStarted(turn.id));
            for message in &turn.messages {
                context.append([message]);
                append_outputs(&mut context, ToolHistoryPosition::Message(message.id()));
            }
            if turn.status == ReplyStatus::Stopped {
                context.record_stop();
            }
            append_outputs(&mut context, ToolHistoryPosition::TurnEnded(turn.id));
        }
        if session.turns.len() == session.project_instructions_after_turns() {
            context.restore_project_instructions(session);
        }
        assert!(
            outputs.next().is_none(),
            "Session {} has an unplaced tool output",
            session.id
        );
        context
    }

    pub fn append<'a>(&mut self, messages: impl IntoIterator<Item = &'a HistoryMessage>) {
        for message in messages {
            match message {
                HistoryMessage::User(user) => {
                    self.recent_speech.clear();
                    self.reasoning_before_user = self.reasoning_tokens;
                    self.item_tokens += estimate::user_tokens(user);
                    let mut content = Vec::with_capacity(
                        user.screenshots.len() + user.documents.len() + user.audios.len() + 1,
                    );
                    for image in &user.screenshots {
                        content.push(json!({
                            "type": "input_image",
                            "image_url": format!("data:image/png;base64,{}", image.png_base64.as_str()),
                        }));
                    }
                    for document in &user.documents {
                        content.push(json!({
                            "type": "input_file",
                            "filename": document.filename,
                            "file_data": document.data_url,
                        }));
                    }
                    for audio in &user.audios {
                        content.push(json!({"type":"input_audio","audio_url":audio.audio_url}));
                    }
                    if let Some(audio) = &user.microphone_wav {
                        content.push(json!({"type":"input_audio","audio_url":format!("data:audio/wav;base64,{audio}")}));
                        content.push(json!({"type":"input_text","text":"这是我通过麦克风发送的语音消息。请直接回应我说的内容，有 speak 工具时优先用语音回答。"}));
                    } else if !user.text.is_empty() {
                        content.push(json!({"type": "input_text", "text": user.text}));
                    }
                    self.items
                        .push(json!({"type":"message", "role":"user", "content":content}));
                }
                HistoryMessage::Assistant(reply) => {
                    self.append_reply(reply, view_images::Boundary::Replay(reply.id))
                }
                HistoryMessage::Collaboration(input) => {
                    self.record_user_text(&collaboration_text(input));
                }
            }
        }
    }

    pub fn include_delegation_results(
        &mut self,
        session: &Session,
        turn: TurnId,
    ) -> HashSet<TaskId> {
        let mut included = HashSet::new();
        let current = session
            .turns
            .last()
            .filter(|entry| entry.id == turn)
            .unwrap_or_else(|| panic!("Missing active turn {turn} for delegation results"));
        for message in &current.messages {
            let HistoryMessage::Collaboration(input) = message else {
                continue;
            };
            let CollaborationContent::TaskResult { result } = &input.content else {
                continue;
            };
            if result.parent_turn != turn {
                continue;
            }
            let text = collaboration_text(input);
            if !self
                .items
                .iter()
                .any(|item| item["role"] == "user" && item["content"][0]["text"] == text)
            {
                // A checkpoint may have summarized or truncated an earlier copy of this result.
                self.record_user_text(&text);
            }
            included.insert(result.task_id);
        }
        included
    }

    pub(crate) fn restore_project_instructions(&mut self, session: &Session) {
        assert!(
            !self.first_item_is_project_instruction,
            "Project instructions are already present in the effective context"
        );
        if let Some(text) = session
            .project_instructions()
            .and_then(|snapshot| snapshot.model_text())
        {
            self.items.insert(0, user_item(&text));
            for (index, _) in &mut self.memory_outputs {
                *index += 1;
            }
            for index in self
                .recent_speech
                .iter_mut()
                .chain(&mut self.recent_screens)
                .chain(&mut self.recent_views)
                .chain(self.pending_views.iter_mut().map(|(index, _)| index))
            {
                *index += 1;
            }
            self.item_tokens += estimate::text_tokens(&text);
            self.first_item_is_project_instruction = true;
        }
    }

    fn record_user_text(&mut self, text: &str) {
        self.reasoning_before_user = self.reasoning_tokens;
        self.item_tokens += estimate::text_tokens(text);
        self.items.push(user_item(text));
    }

    fn prepare_views(&mut self) {
        let indices: Vec<_> = self.pending_views.iter().map(|&(index, _)| index).collect();
        if view_images::prepare_batch(&mut self.items, &indices, &mut self.item_tokens) {
            self.pending_views
                .retain(|&(index, _)| self.items[index]["output"].is_array());
        }
    }

    fn finish_views(&mut self, boundary: view_images::Boundary) -> bool {
        // A result can be journaled after a request snapshot but before its reply.
        // Only the delivery record identifies which reply actually saw that image.
        let mut included = Vec::new();
        self.pending_views.retain(|&(index, delivery)| {
            if let view_images::Boundary::Replay(request) = boundary
                && delivery != Some(request)
            {
                return true;
            }
            included.push(index);
            false
        });
        let prepared =
            view_images::prepare_batch(&mut self.items, &included, &mut self.item_tokens);
        self.recent_views.extend(
            included
                .into_iter()
                .filter(|&index| self.items[index]["output"].is_array()),
        );
        let shrunk = view_images::shrink(
            &mut self.items,
            &mut self.recent_views,
            &mut self.item_tokens,
            boundary,
        );
        prepared || shrunk
    }

    fn record_stop(&mut self) {
        if self.finish_views(view_images::Boundary::Stopped) {
            self.baseline = None;
        }
        self.record_user_text(STOPPED_TURN_CONTEXT);
    }

    pub fn is_stop_marker(item: &Value) -> bool {
        item["content"][0]["text"] == STOPPED_TURN_CONTEXT
            && *item == user_item(STOPPED_TURN_CONTEXT)
    }

    pub(crate) fn from_items(mut items: Vec<Value>) -> Self {
        // An inherited checkpoint can include completed responses after the summary.
        // Remove their reasoning before deriving token totals or item indices.
        let mut after_summary = false;
        items.retain(|item| match item["type"].as_str() {
            Some("compaction" | "compaction_summary") => {
                after_summary = true;
                true
            }
            Some("reasoning") => !after_summary,
            _ => true,
        });
        let mut context = Self::default();
        // Older delegated checkpoints can contain raw memory results.
        let mut memory_calls = HashSet::new();
        // A delegated task may inherit the frame that prompted its assignment.
        let mut screen_calls = HashSet::new();
        let mut view_calls = HashSet::new();
        for (index, item) in items.iter_mut().enumerate() {
            if item["type"] == "function_call"
                && item["name"] == view_images::TOOL
                && let Some(id) = item["call_id"].as_str()
            {
                view_calls.insert(id.to_owned());
            } else if item["type"] == "function_call_output"
                && item["output"].is_array()
                && item["call_id"]
                    .as_str()
                    .is_some_and(|id| view_calls.contains(id))
            {
                context.recent_views.push(index);
            }
            if item["type"] == "function_call"
                && item["name"] == COMPUTER_TOOL
                && let Some(id) = item["call_id"].as_str()
            {
                screen_calls.insert(id.to_owned());
            } else if item["type"] == "function_call_output"
                && item["output"].is_array()
                && item["call_id"]
                    .as_str()
                    .is_some_and(|id| screen_calls.contains(id))
            {
                context.recent_screens.push(index);
            }
            if let Some(tool) = MemoryTool::from_call(item) {
                if let Some(call_id) = item["call_id"].as_str() {
                    memory_calls.insert(call_id.to_owned());
                }
                if tool == MemoryTool::Change {
                    redact_memory_change(item);
                    context.redacted_legacy_items = true;
                }
            } else if item["type"] == "function_call_output"
                && item["call_id"]
                    .as_str()
                    .is_some_and(|id| memory_calls.contains(id))
            {
                item["output"] = json!("");
                context.redacted_legacy_items = true;
            } else if item["type"] == "function_call_output"
                && let Some(output) = item.get_mut("output")
            {
                match output {
                    Value::String(text) => {
                        agentelier_agent_session_store::tool_redaction::redact(text)
                    }
                    Value::Array(parts) => {
                        for part in parts {
                            if part["type"] == "input_text"
                                && let Some(Value::String(text)) = part.get_mut("text")
                            {
                                agentelier_agent_session_store::tool_redaction::redact(text);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        context.count_items(&items);
        context.items = items;
        view_images::prepare_batch(
            &mut context.items,
            &context.recent_views,
            &mut context.item_tokens,
        );
        context
            .recent_views
            .retain(|&index| context.items[index]["output"].is_array());
        context
    }

    fn count_items(&mut self, items: &[Value]) {
        for item in items {
            let tokens = estimate::item_tokens(item);
            self.item_tokens += tokens;
            if item["type"] == "reasoning" {
                self.reasoning_tokens += tokens;
            }
            if item["role"] == "user" {
                self.reasoning_before_user = self.reasoning_tokens;
            }
        }
    }

    pub fn record_reply(&mut self, reply: &Reply) {
        self.append_reply(reply, view_images::Boundary::Completed);
    }

    fn append_reply(&mut self, reply: &Reply, boundary: view_images::Boundary) {
        let consumed_views =
            matches!(reply.result, ResponseResult::Completed(_)) && self.finish_views(boundary);
        // Retire old frames together so consecutive observations can share a
        // stable model prefix. Preserve the latest frame for follow-up questions.
        let consumed_screen = matches!(reply.result, ResponseResult::Completed(_))
            && self.recent_screens.len() >= SCREEN_WINDOW;
        if consumed_screen {
            let older = self.recent_screens.len() - 1;
            for index in self.recent_screens.drain(..older) {
                let item = &mut self.items[index];
                if let Some(parts) = item["output"].as_array() {
                    let receipt = screen_receipt(
                        parts[0]["text"]
                            .as_str()
                            .unwrap_or_else(|| panic!("Desktop tool output has no receipt text")),
                    );
                    self.item_tokens -= estimate::item_tokens(item);
                    item["output"] = receipt;
                    self.item_tokens += estimate::item_tokens(item);
                }
            }
        }
        if matches!(reply.result, ResponseResult::Completed(_)) && !reply.text.is_empty() {
            for &index in &self.recent_speech {
                let item = &mut self.items[index];
                let Some(mut receipt) = item["output"]
                    .as_str()
                    .and_then(|text| serde_json::from_str::<Value>(text).ok())
                else {
                    continue;
                };
                if receipt["interrupted"] == false
                    && receipt["played"]
                        .as_str()
                        .is_some_and(|spoken| repeats_speech(&reply.text, spoken))
                {
                    self.item_tokens -= estimate::item_tokens(item);
                    receipt["played"] = Value::Null;
                    receipt["also_in_reply"] = json!(true);
                    item["output"] = json!(receipt.to_string());
                    self.item_tokens += estimate::item_tokens(item);
                }
            }
        }
        let mut items = reply.context_items().to_vec();
        let mut redacted_tokens = 0;
        for item in &mut items {
            if MemoryTool::from_call(item) == Some(MemoryTool::Change) {
                let original = estimate::item_tokens(item);
                redact_memory_change(item);
                redacted_tokens += original.saturating_sub(estimate::item_tokens(item));
                self.redacted_legacy_items = true;
            }
        }
        self.count_items(&items);
        self.items.extend(items);
        if consumed_screen || consumed_views {
            // The server measured the full images. Resume measured usage after the next reply.
            self.baseline = None;
        } else if matches!(reply.result, ResponseResult::Completed(_))
            && let Some(usage) = reply.usage()
        {
            let memory_tokens = reply
                .memory_context_tokens()
                .map(|tokens| tokens + redacted_tokens)
                .or_else(|| (!self.redacted_legacy_items).then(|| reply.recalled_memory_tokens()));
            // Old server usage includes the original tool bodies, which are no longer in history.
            self.baseline = memory_tokens.zip(reply.tool_declaration_tokens()).map(
                |(memory_tokens, tool_tokens)| UsageBaseline {
                    tool_tokens,
                    usage,
                    covered_tokens: self.item_tokens,
                    covered_reasoning: self.reasoning_tokens,
                    temporary_instruction_tokens: reply.task_instruction_tokens() + memory_tokens,
                },
            );
        }
    }

    pub fn refresh_tool_outputs(&mut self, store: &SessionStore, session: &Session, from: usize) {
        let turn = session
            .turns
            .last()
            .unwrap_or_else(|| panic!("Session {} has tool outputs without a turn", session.id));
        let tail = turn
            .messages
            .last()
            .map_or(ToolHistoryPosition::TurnStarted(turn.id), |message| {
                ToolHistoryPosition::Message(message.id())
            });
        // A concurrent result can belong before the last reply. A delegation can
        // also insert synthetic context. Rebuild in journal order in both cases.
        if let Some(added) = session.tool_outputs().get(from..)
            && added.iter().all(|output| output.after == tail)
            && !turn
                .messages
                .iter()
                .any(|message| matches!(message, HistoryMessage::Collaboration(_)))
        {
            for output in added {
                self.record_tool_output(store, session, output);
            }
            self.prepare_views();
        } else {
            *self = Self::load(store, session);
        }
    }

    fn record_tool_output(&mut self, store: &SessionStore, session: &Session, output: &ToolOutput) {
        let task = &session.tool_tasks()[&output.origin.task];
        let screen = task.name == COMPUTER_TOOL && !output.result.attachments.is_empty();
        if screen {
            self.recent_screens.push(self.items.len());
        }
        if task.name == SPEAK_TOOL {
            self.recent_speech.push(self.items.len());
        }
        let body = if let Some(memory) = memory_output(session, output) {
            assert!(
                output.result.attachments.is_empty(),
                "Memory tool result contains attachments"
            );
            self.memory_outputs.push((self.items.len(), memory));
            self.redacted_legacy_items = true;
            json!("")
        } else if screen
            && task.delivery == RequestDelivery::Succeeded
            && !session
                .tool_outputs()
                .iter()
                .rev()
                .filter(|item| {
                    !item.result.attachments.is_empty()
                        && session.tool_tasks()[&item.origin.task].name == COMPUTER_TOOL
                })
                .take(SCREEN_WINDOW)
                .any(|item| item.id == output.id)
        {
            // Replay the same retirement boundaries without loading older images.
            screen_receipt(&output.result.text)
        } else if output.result.attachments.is_empty() {
            json!(output.result.text)
        } else {
            let session = output.origin.session;
            let mut parts = vec![json!({"type": "input_text", "text": output.result.text})];
            for attachment in &output.result.attachments {
                let data = expect_execution(
                    session,
                    "tool_output_attachment",
                    (|| {
                        let mut file = store
                            .open_attachment(session, &attachment.source)?
                            .ok_or_else(|| {
                                io::Error::new(io::ErrorKind::NotFound, "已提交的工具附件不存在")
                            })?;
                        let mut bytes = Vec::new();
                        file.read_to_end(&mut bytes)?;
                        Ok(STANDARD.encode(bytes))
                    })(),
                );
                parts.push(json!({
                    "type": "input_image",
                    "image_url": format!("data:{};base64,{data}", attachment.mime),
                    "detail": "auto",
                }));
            }
            Value::Array(parts)
        };
        let item = json!({
            "type": "function_call_output",
            "id": output.wire_id(),
            "call_id": output.origin.call_id,
            "output": body,
        });
        if task.name == view_images::TOOL && item["output"].is_array() {
            self.pending_views
                .push((self.items.len(), task.delivery_request()));
        }
        self.item_tokens += estimate::item_tokens(&item);
        self.items.push(item);
    }

    pub(crate) fn bind_checkpoint_memory(&mut self, session: &Session) {
        let positions: BTreeMap<_, _> = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| {
                if item["type"] != "function_call_output" {
                    return None;
                }
                Some((item["id"].as_str()?, index))
            })
            .collect();
        if positions.is_empty() {
            return;
        }
        self.memory_outputs
            .extend(session.tool_outputs().iter().filter_map(|output| {
                let memory = memory_output(session, output)?;
                let &index = positions.get(output.wire_id().as_str())?;
                Some((index, memory))
            }));
    }

    pub fn items(&self) -> &[Value] {
        &self.items
    }

    pub fn tool_tokens(&self) -> u64 {
        self.tool_tokens
    }

    pub fn set_tool_bytes(&mut self, bytes: usize) {
        self.tool_tokens = (bytes as u64).div_ceil(estimate::BYTES_PER_TOKEN);
    }

    pub fn set_memory(
        &mut self,
        summary: Arc<[String]>,
        mut render: impl FnMut(&MemoryToolOutput) -> String,
    ) {
        self.memory_summary = summary;
        let bytes = self.memory_summary.iter().map(String::len).sum();
        self.memory_tokens = Self::task_instruction_tokens(bytes);
        self.memory_overrides.clear();
        for (index, output) in &self.memory_outputs {
            let base = &self.items[*index];
            let mut item = base.clone();
            let mut text = render(output);
            agentelier_agent_session_store::tool_redaction::redact(&mut text);
            item["output"] = Value::String(text);
            self.memory_tokens += estimate::item_tokens(&item) - estimate::item_tokens(base);
            self.memory_overrides.insert(*index, item);
        }
    }

    pub fn memory_summary(&self) -> Option<&[String]> {
        (!self.memory_summary.is_empty()).then_some(&self.memory_summary)
    }

    pub fn memory_overrides(&self) -> &BTreeMap<usize, Value> {
        &self.memory_overrides
    }

    pub fn memory_tokens(&self) -> u64 {
        self.memory_tokens
    }

    pub fn checkpoint_items(&self) -> &[Value] {
        &self.items[usize::from(self.first_item_is_project_instruction)..]
    }

    pub fn measure<'a>(&self, pending: impl IntoIterator<Item = &'a UserMessage>) -> ContextUsage {
        self.measure_with_task_instructions(pending, 0, 0)
    }

    pub fn measure_with_task_instructions<'a>(
        &self,
        pending: impl IntoIterator<Item = &'a UserMessage>,
        active_bytes: usize,
        queued_bytes: usize,
    ) -> ContextUsage {
        let current = self.current_tokens(self.reasoning_before_user) + self.memory_tokens;
        let mut pending = pending.into_iter().peekable();
        // A user boundary makes earlier reasoning count even before the next usage arrives.
        let history = if pending.peek().is_some() {
            self.current_tokens(self.reasoning_tokens) + self.memory_tokens
        } else {
            current
        };
        let pending_user_tokens = Self::pending_user_tokens(pending);
        ContextUsage {
            current: current + Self::task_instruction_tokens(active_bytes),
            projected: history
                + pending_user_tokens
                + Self::task_instruction_tokens(active_bytes + queued_bytes),
            pending_user_tokens,
        }
    }

    pub fn pending_user_tokens<'a>(pending: impl IntoIterator<Item = &'a UserMessage>) -> u64 {
        pending.into_iter().map(estimate::user_tokens).sum()
    }

    pub fn task_instruction_tokens(bytes: usize) -> u64 {
        (bytes as u64).div_ceil(estimate::BYTES_PER_TOKEN)
    }

    fn current_tokens(&self, prior_reasoning: u64) -> u64 {
        let Some(baseline) = &self.baseline else {
            return self.item_tokens
                + estimate::text_tokens(CHAT_DEVELOPER_MESSAGE)
                + self.tool_tokens;
        };
        let unreported_reasoning = if baseline.usage.includes_reasoning {
            0
        } else {
            prior_reasoning.min(baseline.covered_reasoning)
        };
        baseline
            .usage
            .total_tokens
            .saturating_sub(baseline.temporary_instruction_tokens)
            .saturating_add(self.tool_tokens)
            .saturating_sub(baseline.tool_tokens)
            + (self.item_tokens - baseline.covered_tokens)
            + unreported_reasoning
    }
}

fn screen_receipt(text: &str) -> Value {
    Value::String(format!("{text}\n{SCREEN_RECEIPT}"))
}

fn memory_output(session: &Session, output: &ToolOutput) -> Option<MemoryToolOutput> {
    let task = &session.tool_tasks()[&output.origin.task];
    Some(MemoryToolOutput {
        tool: MemoryTool::from_name(&task.name)?,
        turn: output.origin.turn,
        result: Arc::clone(&output.result),
    })
}

fn redact_memory_change(item: &mut Value) {
    let arguments = item["arguments"]
        .as_str()
        .and_then(|text| serde_json::from_str::<Value>(text).ok());
    let mut safe = serde_json::Map::new();
    if let Some(Value::Object(mut arguments)) = arguments {
        for key in ["action", "id", "topic"] {
            if let Some(Value::String(value)) = arguments.remove(key) {
                safe.insert(key.to_owned(), Value::String(value));
            }
        }
    }
    item["arguments"] = Value::String(Value::Object(safe).to_string());
}

fn user_item(text: &str) -> Value {
    json!({
        "type": "message",
        "role": "user",
        "content": [{"type": "input_text", "text": text}],
    })
}

fn collaboration_text(input: &CollaborationInput) -> String {
    let payload = json!(input);
    format!("<collaboration_input>\n{payload}\n</collaboration_input>")
}
