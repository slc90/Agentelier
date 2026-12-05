use crate::{Chat, history};
use agentelier_bridge_connection::{
    ChatEvent, ConnectionEvent, MessageId, ReplyStatus, SessionId, TurnId,
};
use agentelier_ui_runtime::AgentMessage;
use bevy::prelude::*;
use std::{collections::HashMap, sync::Arc};

struct Active {
    assistant: String,
    operation: u64,
    pending: MessageId,
    request: Option<(TurnId, MessageId)>,
    first: bool,
}

#[derive(Resource, Default)]
pub(super) struct Requests {
    active: HashMap<SessionId, Active>,
}

impl Requests {
    pub(super) fn submit(
        &mut self,
        id: SessionId,
        operation: u64,
        pending: MessageId,
        first: bool,
    ) {
        let previous = self.active.insert(
            id,
            Active {
                assistant: String::new(),
                operation,
                pending,
                request: None,
                first,
            },
        );
        assert!(previous.is_none(), "Concurrent requests for session {id}");
    }

    pub(super) fn response(&self, id: SessionId, turn: TurnId) -> Option<(MessageId, &str)> {
        let active = self.active.get(&id)?;
        let (owner, response) = active.request?;
        (owner == turn).then_some((response, &active.assistant))
    }

    #[cfg(feature = "brp")]
    pub(super) fn operation(&self, id: SessionId) -> Option<u64> {
        self.active.get(&id).map(|active| active.operation)
    }

    pub(super) fn progress(&self, id: SessionId, response: MessageId) -> Option<&str> {
        self.active
            .get(&id)
            .filter(|active| {
                active
                    .request
                    .is_some_and(|(_, current)| current == response)
            })
            .map(|active| active.assistant.as_str())
    }

    #[cfg(feature = "brp")]
    pub(super) fn displayed<'a>(
        &'a self,
        id: SessionId,
        turn: &'a agentelier_bridge_connection::Turn,
    ) -> (&'a ReplyStatus, &'a str) {
        if turn.status == ReplyStatus::Pending {
            return match self.response(id, turn.id) {
                Some((_, progress)) => (&turn.status, progress),
                None if self.contains(id) => (&ReplyStatus::Pending, ""),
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

pub(super) fn receive(
    mut events: MessageReader<AgentMessage>,
    mut requests: ResMut<Requests>,
    chat: Res<Chat>,
    mut unread: ResMut<history::Unread>,
    mut commands: Commands,
) {
    for event in events.read() {
        let ConnectionEvent::Chat(event) = &event.0 else {
            continue;
        };
        match event {
            ChatEvent::Accepted {
                operation_id,
                session,
                turn,
                message,
            } => {
                let active = requests
                    .active
                    .get_mut(&session.id)
                    .unwrap_or_else(|| panic!("Acceptance for unknown session {}", session.id));
                assert_eq!(
                    (active.operation, active.pending),
                    (*operation_id, *message)
                );
                assert_eq!(session.turns.last().map(|item| item.id), Some(*turn));
                let first = active.first;
                let session = Arc::clone(session);
                commands.queue(move |world: &mut World| {
                    if first {
                        crate::titles::start(world, &session);
                    }
                    history::record_snapshot(world, session);
                });
            }
            ChatEvent::ResponseStarted {
                session,
                turn,
                response,
            } => {
                let active = requests.active.get_mut(session).unwrap_or_else(|| {
                    panic!("Response started without an active turn in {session}")
                });
                assert!(active.request.replace((*turn, *response)).is_none());
                active.assistant.clear();
            }
            ChatEvent::ResponseRecorded { session, response } => {
                let active = requests.active.get_mut(&session.id).unwrap_or_else(|| {
                    panic!("Response ended without an active turn in {}", session.id)
                });
                assert_eq!(active.request.take().map(|(_, id)| id), Some(*response));
                let session = Arc::clone(session);
                commands.queue(move |world: &mut World| history::record_snapshot(world, session));
            }
            ChatEvent::Progress {
                session,
                response,
                assistant,
            } => {
                if let Some(active) = requests.active.get_mut(session)
                    && active
                        .request
                        .is_some_and(|(_, current)| current == *response)
                {
                    active.assistant.clone_from(assistant);
                }
            }
            ChatEvent::Finished {
                operation_id,
                session,
                status,
            } => {
                let active = requests
                    .active
                    .remove(&session.id)
                    .unwrap_or_else(|| panic!("Completion for unknown session {}", session.id));
                assert_eq!(active.operation, *operation_id);
                if *status == ReplyStatus::Completed
                    && chat.session().is_none_or(|open| open.id != session.id)
                {
                    unread.mark(session.id);
                }
                let session = Arc::clone(session);
                commands.queue(move |world: &mut World| history::record_snapshot(world, session));
            }
        }
    }
}
