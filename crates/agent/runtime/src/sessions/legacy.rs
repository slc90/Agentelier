use super::{HistoryMessage, Reply, ReplyStatus, ResponseResult, Turn, TurnId, UserMessage};
use serde::{Deserialize, Deserializer};
use std::sync::Arc;

#[derive(Deserialize)]
#[serde(untagged)]
enum StoredTurn {
    Events(Turn),
    Pair {
        user: String,
        assistant: String,
        status: ReplyStatus,
    },
    Original {
        user: String,
        reply: Option<Result<String, String>>,
    },
}

pub(super) fn deserialize_turns<'de, D: Deserializer<'de>>(
    input: D,
) -> Result<Vec<Arc<Turn>>, D::Error> {
    let stored = Vec::<StoredTurn>::deserialize(input)?;
    Ok(stored
        .into_iter()
        .enumerate()
        .map(|(index, stored)| {
            Arc::new(match stored {
                StoredTurn::Events(turn) => turn,
                StoredTurn::Pair {
                    user,
                    assistant,
                    status,
                } => old_turn(index, user, assistant, status),
                StoredTurn::Original { user, reply } => {
                    let (text, status) = match reply {
                        Some(Ok(text)) => (text, ReplyStatus::Completed),
                        Some(Err(reason)) => (String::new(), ReplyStatus::Failed(reason)),
                        None => (String::new(), ReplyStatus::Pending),
                    };
                    old_turn(index, user, text, status)
                }
            })
        })
        .collect())
}

// Version-zero UUIDs keep imported IDs stable within a session and distinct from generated UUIDs.
fn id(index: usize, offset: u128) -> uuid::Uuid {
    uuid::Uuid::from_u128(((index as u128) << 2) | offset)
}

pub(super) fn turn_id(index: usize) -> TurnId {
    id(index, 0)
}

pub(super) fn old_turn(index: usize, user: String, text: String, status: ReplyStatus) -> Turn {
    let mut turn = Turn::start(turn_id(index));
    turn.messages.push(HistoryMessage::User(UserMessage {
        id: id(index, 1),
        text: user,
    }));
    if let Some(reply) = old_reply(index, text, &status) {
        turn.messages.push(HistoryMessage::Assistant(reply));
    }
    turn.status = status;
    turn
}

pub(super) fn old_reply(index: usize, text: String, status: &ReplyStatus) -> Option<Reply> {
    let result = match status {
        ReplyStatus::Completed => ResponseResult::Completed(vec![
            serde_json::json!({"role": "assistant", "content": text}),
        ]),
        ReplyStatus::Failed(reason) => ResponseResult::Failed(reason.clone()),
        ReplyStatus::Stopped => ResponseResult::Stopped,
        ReplyStatus::Pending | ReplyStatus::Interrupted => return None,
    };
    Some(Reply {
        id: id(index, 2),
        text,
        result,
    })
}
