use crate::{
    chat::{CHAT_INSTRUCTIONS, CHAT_TOOLS},
    sessions::{HistoryMessage, Reply, ResponseResult, ResponseUsage, Session, UserMessage},
};
use serde_json::{Value, json};

mod estimate;

#[derive(Default)]
pub(crate) struct EffectiveContext {
    items: Vec<Value>,
    item_tokens: u64,
    reasoning_tokens: u64,
    reasoning_before_user: u64,
    baseline: Option<UsageBaseline>,
}

struct UsageBaseline {
    usage: ResponseUsage,
    covered_tokens: u64,
    covered_reasoning: u64,
}

pub(crate) struct ContextUsage {
    pub(crate) current: u64,
    pub(crate) projected: u64,
}

impl EffectiveContext {
    pub(crate) fn restore(session: &Session) -> Self {
        let mut context = Self::default();
        context.append(session.turns.iter().flat_map(|turn| &turn.messages));
        context
    }

    pub(crate) fn append<'a>(&mut self, messages: impl IntoIterator<Item = &'a HistoryMessage>) {
        for message in messages {
            match message {
                HistoryMessage::User(user) => {
                    self.reasoning_before_user = self.reasoning_tokens;
                    self.item_tokens += estimate::text_tokens(&user.text);
                    self.items.push(user_item(user));
                }
                HistoryMessage::Assistant(reply) => self.record_reply(reply),
            }
        }
    }

    pub(crate) fn record_reply(&mut self, reply: &Reply) {
        if let ResponseResult::Completed(items) = &reply.result {
            for item in items {
                let tokens = estimate::item_tokens(item);
                self.item_tokens += tokens;
                if item["type"] == "reasoning" {
                    self.reasoning_tokens += tokens;
                }
            }
            self.items.extend(items.iter().cloned());
            if let Some(usage) = reply.usage {
                self.baseline = Some(UsageBaseline {
                    usage,
                    covered_tokens: self.item_tokens,
                    covered_reasoning: self.reasoning_tokens,
                });
            }
        }
    }

    pub(crate) fn items(&self) -> &[Value] {
        &self.items
    }

    pub(crate) fn measure<'a>(
        &self,
        pending: impl IntoIterator<Item = &'a UserMessage>,
    ) -> ContextUsage {
        let mut pending = pending.into_iter().peekable();
        let current = self.current_tokens(self.reasoning_before_user);
        let projected = if pending.peek().is_some() {
            self.current_tokens(self.reasoning_tokens)
        } else {
            current
        };
        let pending_tokens = pending
            .map(|user| estimate::text_tokens(&user.text))
            .sum::<u64>();
        ContextUsage {
            current,
            projected: projected + pending_tokens,
        }
    }

    fn current_tokens(&self, reasoning_before_user: u64) -> u64 {
        let Some(baseline) = &self.baseline else {
            return self.item_tokens
                + estimate::text_tokens(CHAT_INSTRUCTIONS)
                + estimate::tool_tokens(CHAT_TOOLS);
        };
        let unreported_reasoning = if baseline.usage.includes_reasoning {
            0
        } else {
            reasoning_before_user.min(baseline.covered_reasoning)
        };
        baseline.usage.total_tokens
            + (self.item_tokens - baseline.covered_tokens)
            + unreported_reasoning
    }
}

fn user_item(user: &UserMessage) -> Value {
    json!({
        "type": "message",
        "role": "user",
        "content": [{"type": "input_text", "text": user.text}],
    })
}
