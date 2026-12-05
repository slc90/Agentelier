use crate::sessions::{HistoryMessage, Reply, ResponseResult, Session, UserMessage};
use serde_json::{Value, json};

#[derive(Default)]
pub(crate) struct EffectiveContext {
    items: Vec<Value>,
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
                HistoryMessage::User(user) => self.items.push(user_item(user)),
                HistoryMessage::Assistant(reply) => self.record_reply(reply),
            }
        }
    }

    pub(crate) fn record_reply(&mut self, reply: &Reply) {
        if let ResponseResult::Completed(items) = &reply.result {
            self.items.extend(items.iter().cloned());
        }
    }

    pub(crate) fn items(&self) -> &[Value] {
        &self.items
    }
}

fn user_item(user: &UserMessage) -> Value {
    json!({
        "type": "message",
        "role": "user",
        "content": [{"type": "input_text", "text": user.text}],
    })
}
