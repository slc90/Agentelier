use crate::{Chat, ChatState, Records};
use agentelier_bridge_connection::{
    ConnectionEvent, MessageId, Reply, ReplyStatus, ResponseResult, Session, SessionId, TurnId,
};
use agentelier_ui_runtime::{AgentHost, AgentMessage};
use bevy::prelude::*;
use std::{collections::HashMap, sync::Arc};

struct Active {
    assistant: String,
    operation: u64,
    turn: TurnId,
}

#[derive(Resource, Default)]
pub(super) struct Requests {
    active: HashMap<SessionId, Active>,
}

impl Requests {
    pub(super) fn operation(&self, id: SessionId) -> Option<u64> {
        self.active.get(&id).map(|active| active.operation)
    }

    pub(super) fn active_turn(&self, id: SessionId) -> Option<TurnId> {
        self.active.get(&id).map(|active| active.turn)
    }

    pub(super) fn progress(&self, id: SessionId, turn: TurnId) -> Option<&str> {
        self.active
            .get(&id)
            .filter(|active| active.turn == turn)
            .map(|active| active.assistant.as_str())
    }

    #[cfg(feature = "brp")]
    pub(super) fn displayed<'a>(
        &'a self,
        id: SessionId,
        turn: &'a agentelier_bridge_connection::Turn,
    ) -> (&'a ReplyStatus, &'a str) {
        if turn.status == ReplyStatus::Pending {
            return match self.progress(id, turn.id) {
                Some(progress) => (&turn.status, progress),
                None => (&ReplyStatus::Interrupted, ""),
            };
        }
        (
            &turn.status,
            turn.last_reply().map_or("", |reply| &reply.text),
        )
    }

    pub(super) fn contains(&self, id: SessionId) -> bool {
        self.active.contains_key(&id)
    }
}

pub(super) fn start(world: &mut World, session: Arc<Session>) {
    world
        .resource_mut::<crate::history::History>()
        .record(session.as_ref().into());
    let id = session.id;
    let turn = session
        .turns
        .last()
        .unwrap_or_else(|| panic!("Accepted session has no turns"))
        .id;
    match world.resource::<AgentHost>().reply(session) {
        Ok(operation) => {
            let previous = world.resource_mut::<Requests>().active.insert(
                id,
                Active {
                    operation,
                    turn,
                    assistant: String::new(),
                },
            );
            assert!(previous.is_none(), "Concurrent requests for session {id}");
        }
        Err(reason) => world.resource_scope(|world, chat: Mut<Chat>| {
            finish(
                id,
                turn,
                String::new(),
                ResponseResult::Failed(reason.to_string()),
                &world.resource::<Records>().sessions,
                chat,
            );
        }),
    }
}

fn finish(
    id: SessionId,
    turn: TurnId,
    text: String,
    result: ResponseResult,
    store: &agentelier_bridge_connection::SessionStore,
    mut chat: Mut<Chat>,
) {
    let status = match &result {
        ResponseResult::Completed(_) => ReplyStatus::Completed,
        ResponseResult::Stopped => ReplyStatus::Stopped,
        ResponseResult::Failed(reason) => ReplyStatus::Failed(reason.clone()),
    };
    let reply = Reply {
        id: MessageId::new_v4(),
        text,
        result,
    };
    let selected = matches!(chat.state, ChatState::Open(open) if open == id);
    if let Some(cached) = chat.bypass_change_detection().cache.get_mut(id) {
        store.finish_turn(Arc::make_mut(cached), turn, reply, status);
        if selected {
            chat.set_changed();
        }
    } else {
        let mut session = store.load(id).unwrap_or_else(|error| {
            tracing::error!(session = %id, event = "response_recorded", %error, "加载执行会话失败");
            panic!("Could not load running session {id}: {error}");
        });
        store.finish_turn(&mut session, turn, reply, status);
    }
}

pub(super) fn receive(
    mut events: MessageReader<AgentMessage>,
    mut unread: ResMut<crate::history::Unread>,
    mut requests: ResMut<Requests>,
    records: Res<Records>,
    mut chat: ResMut<Chat>,
) {
    for event in events.read() {
        match &event.0 {
            ConnectionEvent::ChatProgress {
                session_id,
                operation_id,
                assistant,
            } => {
                if let Some(active) = requests.active.get_mut(session_id)
                    && active.operation == *operation_id
                {
                    active.assistant.clone_from(assistant);
                }
            }
            ConnectionEvent::ChatFinished {
                session_id,
                operation_id,
                assistant,
                result,
            } if requests.operation(*session_id) == Some(*operation_id) => {
                let active = requests
                    .active
                    .remove(session_id)
                    .unwrap_or_else(|| panic!("Matched operation disappeared"));
                finish(
                    *session_id,
                    active.turn,
                    assistant.clone(),
                    result.clone(),
                    &records.sessions,
                    chat.reborrow(),
                );
                if matches!(result, ResponseResult::Completed(_))
                    && chat
                        .session()
                        .is_none_or(|session| session.id != *session_id)
                {
                    unread.mark(*session_id);
                }
            }
            _ => {}
        }
    }
}
