use crate::{CompactionTarget, MotionTarget, ReplyTarget, Stage};
use agentelier_bridge_connection::{
    AssistantMessage, ChatEvent, MessageId, ReplyStatus, ReplyUpdate, ResponseResult, SessionId,
    ToolActivity, TurnId, UserMessage,
};
use bevy::prelude::*;
use std::collections::{HashMap, HashSet};

pub struct ChatActivityPlugin;

impl Plugin for ChatActivityPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ChatActivity>()
            .init_resource::<Unread>();
    }
}

#[derive(Default, Resource)]
pub struct Unread(HashSet<SessionId>);

impl Unread {
    pub fn contains(&self, id: SessionId) -> bool {
        self.0.contains(&id)
    }

    pub fn clear(&mut self, id: SessionId) {
        self.0.remove(&id);
    }
}

enum ToolPhase {
    Running(MessageId),
    Returning(MessageId),
}

struct Active {
    speech: HashMap<String, String>,
    assistant: String,
    messages: Vec<AssistantMessage>,
    operation: u64,
    turn: TurnId,
    preparing: Option<MessageId>,
    response: Option<MessageId>,
    boundary: Option<MessageId>,
    tool_activity: Option<ToolPhase>,
    returning: bool,
    reconnecting: bool,
}

pub struct CompactionActivity {
    pub target: CompactionTarget,
    pub after_reply: Option<MessageId>,
    pub stage: Stage,
}

#[derive(Resource, Default)]
pub struct ChatActivity {
    active: HashMap<SessionId, Active>,
    pending: HashMap<SessionId, Vec<UserMessage>>,
    background: ToolActivity,
    structure: u64,
    settling: Option<(ReplyTarget, Stage)>,
    compactions: Vec<CompactionActivity>,
}

impl ChatActivity {
    pub fn background(&self) -> &ToolActivity {
        &self.background
    }

    pub fn set_background(&mut self, activity: ToolActivity) {
        if self.background.using_tools != activity.using_tools {
            self.structure += 1;
        }
        self.background = activity;
    }

    pub fn is_working(&self, session: SessionId) -> bool {
        self.is_active(session) || self.background.busy_sessions.contains(&session)
    }

    pub fn structure(&self) -> u64 {
        self.structure
    }

    pub fn submit(&mut self, id: SessionId, user: UserMessage) {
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

    pub fn change_view(&mut self) {
        self.clear_settling();
        let before = self.compactions.len();
        self.compactions
            .retain(|activity| activity.stage == Stage::Compacting);
        if before != self.compactions.len() {
            self.structure += 1;
        }
    }

    pub fn finish_motion(&mut self, target: MotionTarget) {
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
            MotionTarget::Preparing | MotionTarget::Reply(_) => {}
        }
    }

    pub fn compactions(&self, id: SessionId) -> impl Iterator<Item = &CompactionActivity> {
        self.compactions
            .iter()
            .filter(move |activity| activity.target.session == id)
    }

    fn settle(&mut self, session: SessionId, response: MessageId, stage: Stage) {
        self.settling = Some((ReplyTarget { session, response }, stage));
        self.structure += 1;
    }

    pub fn speech(&self, session: SessionId, call_id: &str) -> Option<&str> {
        self.active
            .get(&session)?
            .speech
            .get(call_id)
            .map(String::as_str)
    }

    pub fn opening(&self, session: SessionId, response: MessageId) -> Option<&str> {
        let active = self.active.get(&session)?;
        if active.response != Some(response) {
            return None;
        }
        active.speech.values().next().map(String::as_str)
    }

    pub fn stage(&self, session: SessionId, response: MessageId, text: &str) -> Stage {
        if let Some((target, stage)) = self.settling
            && target.session == session
            && target.response == response
        {
            return stage;
        }
        if let Some(active) = self.active.get(&session) {
            match active.tool_activity {
                Some(ToolPhase::Running(target)) if target == response => {
                    return Stage::UsingTools;
                }
                Some(ToolPhase::Returning(target)) if target == response => {
                    return Stage::Thinking { returning: true };
                }
                _ => {}
            }
            if active.response == Some(response) {
                return if active.reconnecting {
                    Stage::Reconnecting
                } else if text.is_empty() {
                    Stage::Thinking {
                        returning: active.returning,
                    }
                } else {
                    Stage::Speaking
                };
            }
        }
        Stage::Hidden
    }

    pub fn pending(&self, id: SessionId) -> &[UserMessage] {
        self.pending.get(&id).map_or(&[], Vec::as_slice)
    }

    pub fn preparing_user(&self, id: SessionId) -> Option<MessageId> {
        match self.active.get(&id) {
            Some(active) => active.preparing,
            None => self.pending(id).first().map(|user| user.id),
        }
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

    pub fn response(&self, id: SessionId, turn: TurnId) -> Option<(MessageId, &str)> {
        let active = self.active.get(&id)?;
        (active.turn == turn).then_some((active.response?, active.assistant.as_str()))
    }

    #[cfg(feature = "brp")]
    pub fn operation(&self, id: SessionId) -> Option<u64> {
        self.active.get(&id).map(|active| active.operation)
    }

    pub fn response_messages(
        &self,
        id: SessionId,
        turn: TurnId,
    ) -> Option<(MessageId, &[AssistantMessage])> {
        let active = self.active.get(&id)?;
        (active.turn == turn).then_some((active.response?, &active.messages))
    }

    pub fn progress_messages(
        &self,
        id: SessionId,
        response: MessageId,
    ) -> Option<&[AssistantMessage]> {
        self.active
            .get(&id)
            .filter(|active| active.response == Some(response))
            .map(|active| active.messages.as_slice())
    }

    #[cfg(feature = "brp")]
    pub fn displayed<'a>(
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

    pub fn is_active(&self, id: SessionId) -> bool {
        self.active.contains_key(&id)
    }

    pub fn contains(&self, id: SessionId) -> bool {
        self.active.contains_key(&id) || self.pending.contains_key(&id)
    }

    pub fn apply(&mut self, event: &ChatEvent, selected: Option<SessionId>, unread: &mut Unread) {
        match event {
            ChatEvent::SpeechProgress {
                session,
                call_id,
                text,
            } => {
                if let Some(active) = self.active.get_mut(session) {
                    active.speech.insert(call_id.clone(), text.clone());
                    self.structure += 1;
                }
            }
            ChatEvent::SessionUpdated { .. } => {}
            ChatEvent::TurnStarted {
                session,
                turn,
                operation_id,
            } => {
                let preparing = self.pending(*session).first().map(|user| user.id);
                let previous = self.active.insert(
                    *session,
                    Active {
                        operation: *operation_id,
                        turn: *turn,
                        preparing,
                        response: None,
                        boundary: None,
                        returning: false,
                        reconnecting: false,
                        tool_activity: None,
                        speech: HashMap::new(),
                        assistant: String::new(),
                        messages: Vec::new(),
                    },
                );
                assert!(previous.is_none(), "Concurrent turns for {session}");
            }
            ChatEvent::Accepted {
                session, messages, ..
            } => {
                self.remove_pending(session.id, messages);
            }
            ChatEvent::ResponseStarted {
                session,
                turn,
                response,
            } => {
                let active = self.active.get_mut(session).unwrap_or_else(|| {
                    panic!("Response started without an active turn in {session}")
                });
                assert_eq!(active.turn, *turn);
                assert!(active.response.replace(*response).is_none());
                active.preparing = None;
                active.returning = active.boundary.take().is_some();
                active.tool_activity = None;
                active.reconnecting = false;
                active.speech.clear();
                active.assistant.clear();
                active.messages.clear();
                self.structure += 1;
            }
            ChatEvent::ToolPhase {
                session,
                response,
                active: using_tools,
            } => {
                let active = self.active.get_mut(session).unwrap_or_else(|| {
                    panic!("Tool phase changed without an active turn in {session}")
                });
                active.tool_activity = Some(if *using_tools {
                    ToolPhase::Running(*response)
                } else {
                    ToolPhase::Returning(*response)
                });
                self.structure += 1;
            }
            ChatEvent::ResponseRecorded { session, response } => {
                let active = self.active.get_mut(&session.id).unwrap_or_else(|| {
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
                if matches!(saved.result, ResponseResult::Failed(_)) && selected == Some(session.id)
                {
                    self.settle(session.id, *response, Stage::Failure);
                }
            }
            ChatEvent::Progress {
                session,
                response,
                update,
                reconnecting,
            } => {
                if let Some(active) = self.active.get_mut(session)
                    && active.response == Some(*response)
                {
                    let messages = match update {
                        ReplyUpdate::Append(delta) => {
                            active
                                .messages
                                .last_mut()
                                .unwrap_or_else(|| panic!("Missing visible message"))
                                .text
                                .push_str(delta);
                            active.assistant.push_str(delta);
                            return;
                        }
                        ReplyUpdate::Replace(messages) => messages,
                    };
                    let shape = |message: &AssistantMessage| (message.output_index, message.phase);
                    if active.reconnecting != *reconnecting
                        || !active
                            .messages
                            .iter()
                            .filter(|message| !message.text.is_empty())
                            .map(shape)
                            .eq(messages
                                .iter()
                                .filter(|message| !message.text.is_empty())
                                .map(shape))
                    {
                        self.structure += 1;
                    }
                    active.speech.clear();
                    active.assistant.clear();
                    for message in messages.iter().filter(|message| !message.text.is_empty()) {
                        if !active.assistant.is_empty() {
                            active.assistant.push('\n');
                        }
                        active.assistant.push_str(&message.text);
                    }
                    active.messages.clone_from(messages);
                    active.reconnecting = *reconnecting;
                }
            }
            ChatEvent::CompactionStarted {
                session,
                turn,
                compaction,
            } => {
                let active = self.active.get_mut(session).unwrap_or_else(|| {
                    panic!("Compaction started without an active turn in {session}")
                });
                assert_eq!(active.turn, *turn);
                assert!(
                    active.response.is_none(),
                    "Compaction overlapped an open reply in {session}"
                );
                active.tool_activity = None;
                let after_reply = active.boundary;
                self.compactions.push(CompactionActivity {
                    target: CompactionTarget {
                        session: *session,
                        turn: *turn,
                        id: *compaction,
                    },
                    after_reply,
                    stage: Stage::Compacting,
                });
                self.structure += 1;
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
                let index = self
                    .compactions
                    .iter()
                    .position(|activity| activity.target == target)
                    .unwrap_or_else(|| panic!("Compaction {compaction} finished without a start"));
                if selected == Some(*session) {
                    self.compactions[index].stage = if result.is_ok() {
                        Stage::CompactionSuccess
                    } else {
                        Stage::CompactionFailure
                    };
                } else {
                    self.compactions.remove(index);
                }
                self.structure += 1;
            }
            ChatEvent::Finished {
                operation_id,
                session,
                status,
                discarded,
            } => {
                let active = self
                    .active
                    .remove(&session.id)
                    .unwrap_or_else(|| panic!("Completion for unknown session {}", session.id));
                assert_eq!(active.operation, *operation_id);
                self.remove_pending(session.id, discarded);
                self.compactions.retain(|activity| {
                    activity.target.session != session.id || activity.stage != Stage::Compacting
                });
                if *status == ReplyStatus::Completed {
                    if selected != Some(session.id) {
                        unread.0.insert(session.id);
                    } else if self.pending(session.id).is_empty()
                        && let Some(response) = active.boundary
                    {
                        self.settle(session.id, response, Stage::Settling);
                    }
                }
            }
            ChatEvent::BackgroundStopUnconfirmed { .. } => {}
        }
    }
}
