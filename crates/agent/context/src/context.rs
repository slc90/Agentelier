use agentelier_agent_models::ResponseUsage;
use agentelier_agent_session_store::{
    CollaborationContent, CollaborationInput, ContextEvent, ContextSource, HistoryMessage, Reply,
    ReplyStatus, ResponseResult, Session, SessionStore, TaskId, ToolHistoryPosition, ToolOutput,
    TurnId, UserMessage, expect_execution,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    io::{self, Read},
};

use crate::estimate;

pub const CHAT_DEVELOPER_MESSAGE: &str = "1. 你的名字是 GPT。\n\
2. 程序可执行文件所在目录下的 data/gpt_space/ 是你的空间，你可以任意修改这里面的内容。\n\
3. 使用通俗易懂的话语与用户交流。\n\
4. 持续推进任务，直到完成或报告失败。";
const STOPPED_TURN_CONTEXT: &str =
    "<turn_aborted>\nThe user interrupted the previous turn on purpose.\n</turn_aborted>";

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
}

struct UsageBaseline {
    usage: ResponseUsage,
    covered_tokens: u64,
    prior_reasoning: u64,
    temporary_instruction_tokens: u64,
}

pub struct ContextUsage {
    pub current: u64,
    pub projected: u64,
}

impl EffectiveContext {
    pub fn load(store: &SessionStore, session: &Session) -> Self {
        store.restore_context(
            session,
            |source| match source {
                ContextSource::History(session) => Self::restore(store, session),
                ContextSource::Checkpoint {
                    items,
                    project_instructions_initialized,
                } => {
                    let mut context = Self::from_items(items);
                    if project_instructions_initialized {
                        context.restore_project_instructions(session);
                    }
                    context
                }
            },
            |context, event| match event {
                ContextEvent::ProjectInstructionsInitialized => {
                    context.restore_project_instructions(session);
                }
                ContextEvent::Message(message) => context.append([message]),
                ContextEvent::ToolOutput(output) => context.record_tool_output(store, output),
                ContextEvent::TurnStopped => context.record_user_text(STOPPED_TURN_CONTEXT),
            },
        )
    }

    fn restore(store: &SessionStore, session: &Session) -> Self {
        let mut context = Self::default();
        let mut outputs = session.tool_outputs().iter().peekable();
        let mut append_outputs = |context: &mut Self, position| {
            while let Some(output) = outputs.next_if(|output| output.after == position) {
                context.record_tool_output(store, output);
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
                context.record_user_text(STOPPED_TURN_CONTEXT);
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
                HistoryMessage::User(user) => self.record_user_text(&user.text),
                HistoryMessage::Assistant(reply) => self.record_reply(reply),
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
            self.items.insert(0, user_item(text));
            self.item_tokens += estimate::text_tokens(text);
            self.first_item_is_project_instruction = true;
        }
    }

    fn record_user_text(&mut self, text: &str) {
        self.reasoning_before_user = self.reasoning_tokens;
        self.item_tokens += estimate::text_tokens(text);
        self.items.push(user_item(text));
    }

    pub(crate) fn from_items(items: Vec<Value>) -> Self {
        let mut context = Self::default();
        context.count_items(&items);
        context.items = items;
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
        let items = reply.context_items();
        self.count_items(items);
        self.items.extend(items.iter().cloned());
        if matches!(reply.result, ResponseResult::Completed(_))
            && let Some(usage) = reply.usage()
        {
            self.baseline = Some(UsageBaseline {
                usage,
                covered_tokens: self.item_tokens,
                prior_reasoning: self.reasoning_before_user,
                temporary_instruction_tokens: reply.task_instruction_tokens()
                    + reply.recalled_memory_tokens(),
            });
        }
    }

    fn record_tool_output(&mut self, store: &SessionStore, output: &ToolOutput) {
        let body = if output.result.attachments.is_empty() {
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
        self.item_tokens += estimate::item_tokens(&item);
        self.items.push(item);
    }

    pub fn items(&self) -> &[Value] {
        &self.items
    }

    pub fn set_tools(&mut self, declarations: &[Value]) {
        self.tool_tokens = estimate::tool_tokens(declarations);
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
        let current = self.current_tokens();
        let pending_tokens = pending
            .into_iter()
            .map(|user| estimate::text_tokens(&user.text))
            .sum::<u64>();
        ContextUsage {
            current: current + Self::task_instruction_tokens(active_bytes),
            projected: current
                + pending_tokens
                + Self::task_instruction_tokens(active_bytes + queued_bytes),
        }
    }

    pub fn task_instruction_tokens(bytes: usize) -> u64 {
        (bytes as u64).div_ceil(estimate::BYTES_PER_TOKEN)
    }

    fn current_tokens(&self) -> u64 {
        let Some(baseline) = &self.baseline else {
            return self.item_tokens
                + estimate::text_tokens(CHAT_DEVELOPER_MESSAGE)
                + self.tool_tokens;
        };
        let unreported_reasoning = if baseline.usage.includes_reasoning {
            0
        } else {
            baseline.prior_reasoning
        };
        baseline
            .usage
            .total_tokens
            .saturating_sub(baseline.temporary_instruction_tokens)
            + (self.item_tokens - baseline.covered_tokens)
            + unreported_reasoning
    }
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
