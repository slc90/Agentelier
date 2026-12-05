use crate::{
    chat::{CHAT_INSTRUCTIONS, CHAT_TOOLS},
    sessions::{HistoryMessage, Reply, ResponseResult, Session, UserMessage},
};
use serde_json::{Value, json};

mod estimate;

#[derive(Default)]
pub(crate) struct EffectiveContext {
    items: Vec<Value>,
    item_tokens: u64,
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
                    self.item_tokens += estimate::text_tokens(&user.text);
                    self.items.push(user_item(user));
                }
                HistoryMessage::Assistant(reply) => self.record_reply(reply),
            }
        }
    }

    pub(crate) fn record_reply(&mut self, reply: &Reply) {
        if let ResponseResult::Completed(items) = &reply.result {
            self.item_tokens += items.iter().map(estimate::item_tokens).sum::<u64>();
            self.items.extend(items.iter().cloned());
        }
    }

    pub(crate) fn items(&self) -> &[Value] {
        &self.items
    }

    pub(crate) fn measure<'a>(
        &self,
        pending: impl IntoIterator<Item = &'a UserMessage>,
    ) -> ContextUsage {
        let current = self.item_tokens
            + estimate::text_tokens(CHAT_INSTRUCTIONS)
            + estimate::tool_tokens(CHAT_TOOLS);
        let pending = pending
            .into_iter()
            .map(|user| estimate::text_tokens(&user.text))
            .sum::<u64>();
        ContextUsage {
            current,
            projected: current + pending,
        }
    }
}

fn user_item(user: &UserMessage) -> Value {
    json!({
        "type": "message",
        "role": "user",
        "content": [{"type": "input_text", "text": user.text}],
    })
}
