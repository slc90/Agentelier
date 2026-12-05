use crate::chat::{CHAT_INSTRUCTIONS, CHAT_TOOLS};
use agentelier_agent_models::ResponseUsage;
use agentelier_agent_session_store::{HistoryMessage, Reply, ResponseResult, Session, UserMessage};
use serde_json::{Value, json};

pub(crate) mod estimate;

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
    prior_reasoning: u64,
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
                    self.accept_user(user);
                }
                HistoryMessage::Assistant(reply) => self.record_reply(reply),
            }
        }
    }

    pub(crate) fn accept_user(&mut self, user: &UserMessage) {
        self.reasoning_before_user = self.reasoning_tokens;
        self.item_tokens += estimate::text_tokens(&user.text);
        self.items.push(user_item(user));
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

    pub(crate) fn record_reply(&mut self, reply: &Reply) {
        if let ResponseResult::Completed(items) = &reply.result {
            self.count_items(items);
            self.items.extend(items.iter().cloned());
            if let Some(usage) = reply.usage() {
                self.baseline = Some(UsageBaseline {
                    usage,
                    covered_tokens: self.item_tokens,
                    prior_reasoning: self.reasoning_before_user,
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
        let current = self.current_tokens();
        let pending_tokens = pending
            .into_iter()
            .map(|user| estimate::text_tokens(&user.text))
            .sum::<u64>();
        ContextUsage {
            current,
            projected: current + pending_tokens,
        }
    }

    fn current_tokens(&self) -> u64 {
        let Some(baseline) = &self.baseline else {
            return self.item_tokens
                + estimate::text_tokens(CHAT_INSTRUCTIONS)
                + estimate::tool_tokens(CHAT_TOOLS);
        };
        let unreported_reasoning = if baseline.usage.includes_reasoning {
            0
        } else {
            baseline.prior_reasoning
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
