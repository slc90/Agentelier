use crate::{
    Chat,
    assistant::{CompactionTarget, MotionTarget, ReplyTarget, Stage},
    history,
};
use agentelier_bridge_connection::{
    ChatEvent, ConnectionEvent, MessageId, ReplyStatus, ResponseResult, SessionId, TurnId,
    UserMessage,
};
use agentelier_ui_agent_host::AgentMessage;
use bevy::prelude::*;
use std::{collections::HashMap, sync::Arc};

struct Active {
    assistant: String,
    operation: u64,
    turn: TurnId,
    response: Option<MessageId>,
    boundary: Option<MessageId>,
    returning: bool,
}

pub(super) struct CompactionActivity {
    pub(super) target: CompactionTarget,
    pub(super) after_reply: Option<MessageId>,
    pub(super) stage: Stage,
}

#[derive(Resource, Default)]
pub(super) struct Requests {
    active: HashMap<SessionId, Active>,
    pending: HashMap<SessionId, Vec<UserMessage>>,
    pub(super) structure: u64,
    settling: Option<(ReplyTarget, Stage)>,
    compactions: Vec<CompactionActivity>,
}

impl Requests {
    pub(super) fn submit(&mut self, id: SessionId, user: UserMessage) {
        if self
            .settling
            .is_some_and(|(_, stage)| stage == Stage::Settling)
        {
            self.clear_settling();
        }
        self.pending.entry(id).or_default().push(user);
        self.structure += 1;
    }

    fn clear_settling(&mut self) {
        if self.settling.take().is_some() {
            self.structure += 1;
        }
    }

    pub(super) fn change_view(&mut self) {
        self.clear_settling();
        let before = self.compactions.len();
        self.compactions
            .retain(|activity| activity.stage == Stage::Compacting);
        if before != self.compactions.len() {
            self.structure += 1;
        }
    }

    pub(super) fn finish_motion(&mut self, target: MotionTarget) {
        match target {
            MotionTarget::Reply(target)
                if self.settling.is_some_and(|(playing, _)| playing == target) =>
            {
                self.clear_settling();
            }
            MotionTarget::Compaction(target) => {
                let before = self.compactions.len();
                self.compactions
                    .retain(|activity| activity.target != target);
                if before != self.compactions.len() {
                    self.structure += 1;
                }
            }
            MotionTarget::Reply(_) => {}
        }
    }

    pub(super) fn compactions(&self, id: SessionId) -> impl Iterator<Item = &CompactionActivity> {
        self.compactions
            .iter()
            .filter(move |activity| activity.target.session == id)
    }

    fn settle(&mut self, session: SessionId, response: MessageId, stage: Stage) {
        self.settling = Some((ReplyTarget { session, response }, stage));
        self.structure += 1;
    }

    pub(super) fn stage(&self, session: SessionId, response: MessageId, text: &str) -> Stage {
        if let Some((target, stage)) = self.settling
            && target.session == session
            && target.response == response
        {
            return stage;
        }
        if let Some(active) = self.active.get(&session)
            && active.response == Some(response)
        {
            return if text.is_empty() {
                Stage::Thinking {
                    returning: active.returning,
                }
            } else {
                Stage::Speaking
            };
        }
        Stage::Hidden
    }

    pub(super) fn pending(&self, id: SessionId) -> &[UserMessage] {
        self.pending.get(&id).map_or(&[], Vec::as_slice)
    }

    fn remove_pending(&mut self, id: SessionId, messages: &[MessageId]) {
        if messages.is_empty() {
            return;
        }
        let users = self
            .pending
            .get_mut(&id)
            .unwrap_or_else(|| panic!("No pending messages in session {id}"));
        let before = users.len();
        users.retain(|user| !messages.contains(&user.id));
        assert_eq!(
            before - users.len(),
            messages.len(),
            "Unknown submitted message in {id}"
        );
        if users.is_empty() {
            self.pending.remove(&id);
        }
        self.structure += 1;
    }

    pub(super) fn response(&self, id: SessionId, turn: TurnId) -> Option<(MessageId, &str)> {
        let active = self.active.get(&id)?;
        (active.turn == turn).then_some((active.response?, active.assistant.as_str()))
    }

    #[cfg(feature = "brp")]
    pub(super) fn operation(&self, id: SessionId) -> Option<u64> {
        self.active.get(&id).map(|active| active.operation)
    }

    pub(super) fn progress(&self, id: SessionId, response: MessageId) -> Option<&str> {
        self.active
            .get(&id)
            .filter(|active| active.response == Some(response))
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

    pub(super) fn is_active(&self, id: SessionId) -> bool {
        self.active.contains_key(&id)
    }

    pub(super) fn contains(&self, id: SessionId) -> bool {
        self.active.contains_key(&id) || self.pending.contains_key(&id)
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
            ChatEvent::TurnStarted {
                session,
                turn,
                operation_id,
            } => {
                let previous = requests.active.insert(
                    *session,
                    Active {
                        operation: *operation_id,
                        turn: *turn,
                        response: None,
                        boundary: None,
                        returning: false,
                        assistant: String::new(),
                    },
                );
                assert!(previous.is_none(), "Concurrent turns for {session}");
            }
            ChatEvent::Accepted {
                session,
                messages,
                first,
            } => {
                requests.remove_pending(session.id, messages);
                let first = *first;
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
                assert_eq!(active.turn, *turn);
                assert!(active.response.replace(*response).is_none());
                active.returning = active.boundary.take().is_some();
                active.assistant.clear();
                requests.structure += 1;
            }
            ChatEvent::ResponseRecorded { session, response } => {
                let active = requests.active.get_mut(&session.id).unwrap_or_else(|| {
                    panic!("Response ended without an active turn in {}", session.id)
                });
                assert_eq!(active.response.take(), Some(*response));
                let saved = session
                    .turns
                    .last()
                    .and_then(|turn| turn.last_reply())
                    .unwrap_or_else(|| panic!("Missing recorded response {response}"));
                assert_eq!(saved.id, *response);
                active.boundary =
                    matches!(saved.result, ResponseResult::Completed(_)).then_some(*response);
                if matches!(saved.result, ResponseResult::Failed(_))
                    && chat.session().is_some_and(|open| open.id == session.id)
                {
                    requests.settle(session.id, *response, Stage::Failure);
                }
                let session = Arc::clone(session);
                commands.queue(move |world: &mut World| history::record_snapshot(world, session));
            }
            ChatEvent::Progress {
                session,
                response,
                assistant,
            } => {
                if let Some(active) = requests.active.get_mut(session)
                    && active.response == Some(*response)
                {
                    active.assistant.clone_from(assistant);
                }
            }
            ChatEvent::CompactionStarted {
                session,
                turn,
                compaction,
            } => {
                let active = requests.active.get(session).unwrap_or_else(|| {
                    panic!("Compaction started without an active turn in {session}")
                });
                assert_eq!(active.turn, *turn);
                assert!(
                    active.response.is_none(),
                    "Compaction overlapped an open reply in {session}"
                );
                let after_reply = active.boundary;
                requests.compactions.push(CompactionActivity {
                    target: CompactionTarget {
                        session: *session,
                        turn: *turn,
                        id: *compaction,
                    },
                    after_reply,
                    stage: Stage::Compacting,
                });
                requests.structure += 1;
            }
            ChatEvent::CompactionFinished {
                session,
                turn,
                compaction,
                result,
            } => {
                let target = CompactionTarget {
                    session: *session,
                    turn: *turn,
                    id: *compaction,
                };
                let index = requests
                    .compactions
                    .iter()
                    .position(|activity| activity.target == target)
                    .unwrap_or_else(|| panic!("Compaction {compaction} finished without a start"));
                if chat.session().is_some_and(|open| open.id == *session) {
                    requests.compactions[index].stage = if result.is_ok() {
                        Stage::CompactionSuccess
                    } else {
                        Stage::CompactionFailure
                    };
                } else {
                    requests.compactions.remove(index);
                }
                requests.structure += 1;
            }
            ChatEvent::Finished {
                operation_id,
                session,
                status,
                discarded,
            } => {
                let active = requests
                    .active
                    .remove(&session.id)
                    .unwrap_or_else(|| panic!("Completion for unknown session {}", session.id));
                assert_eq!(active.operation, *operation_id);
                requests.remove_pending(session.id, discarded);
                if *status == ReplyStatus::Completed {
                    if chat.session().is_none_or(|open| open.id != session.id) {
                        unread.mark(session.id);
                    } else if requests.pending(session.id).is_empty()
                        && let Some(response) = active.boundary
                    {
                        requests.settle(session.id, response, Stage::Settling);
                    }
                }
                let session = Arc::clone(session);
                commands.queue(move |world: &mut World| history::record_snapshot(world, session));
            }
        }
    }
}
