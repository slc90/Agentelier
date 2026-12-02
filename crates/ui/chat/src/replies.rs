use crate::{Chat, ChatState, Records};
use agentelier_bridge_connection::{
    ConnectionEvent, ReplyStatus, Session, SessionId, SessionStore, Turn,
};
use agentelier_ui_runtime::{AgentHost, AgentMessage};
use bevy::prelude::*;
use std::{collections::HashMap, io, sync::Arc};

struct Active {
    assistant: String,
    operation: u64,
    turn: usize,
}

pub(super) struct Finished {
    turn: usize,
    assistant: String,
    status: ReplyStatus,
}

impl Finished {
    pub(super) fn save(&self, store: &SessionStore, session: &mut Session) -> io::Result<()> {
        let turn = session
            .turns
            .get_mut(self.turn)
            .unwrap_or_else(|| panic!("Missing turn {} in session {}", self.turn, session.id));
        let turn = Arc::make_mut(turn);
        let assistant = std::mem::replace(&mut turn.assistant, self.assistant.clone());
        let status = std::mem::replace(&mut turn.status, self.status.clone());
        if let Err(error) = store.save(session) {
            let turn = Arc::make_mut(&mut session.turns[self.turn]);
            turn.assistant = assistant;
            turn.status = status;
            return Err(error);
        }
        Ok(())
    }

    fn persist(&self, id: SessionId, store: &SessionStore, mut chat: Mut<Chat>) -> io::Result<()> {
        let selected = matches!(chat.state, ChatState::Open(open) if open == id);
        if let Some(cached) = chat.bypass_change_detection().cache.get_mut(id) {
            let result = self.save(store, Arc::make_mut(cached));
            if selected {
                chat.set_changed();
            }
            result
        } else {
            self.save(store, &mut store.load(id)?)
        }
    }
}

#[derive(Resource, Default)]
pub(super) struct Requests {
    active: HashMap<SessionId, Active>,
    pub(super) unsaved: HashMap<SessionId, Finished>,
}

impl Requests {
    pub(super) fn operation(&self, id: SessionId) -> Option<u64> {
        self.active.get(&id).map(|active| active.operation)
    }

    pub(super) fn active_turn(&self, id: SessionId) -> Option<usize> {
        self.active.get(&id).map(|active| active.turn)
    }

    pub(super) fn progress(&self, id: SessionId, turn: usize) -> Option<&str> {
        self.active
            .get(&id)
            .filter(|active| active.turn == turn)
            .map(|active| active.assistant.as_str())
    }

    pub(super) fn displayed<'a>(
        &'a self,
        id: SessionId,
        index: usize,
        turn: &'a Turn,
    ) -> (&'a ReplyStatus, &'a str) {
        if let Some(finished) = self
            .unsaved
            .get(&id)
            .filter(|finished| finished.turn == index)
        {
            return (&finished.status, &finished.assistant);
        }
        if turn.status == ReplyStatus::Pending {
            return match self.progress(id, index) {
                Some(progress) => (&turn.status, progress),
                None => (&ReplyStatus::Interrupted, &turn.assistant),
            };
        }
        (&turn.status, &turn.assistant)
    }

    pub(super) fn contains(&self, id: SessionId) -> bool {
        self.active.contains_key(&id)
    }
}

pub(super) fn retry_save(world: &mut World, id: SessionId) -> io::Result<()> {
    if world.resource::<Requests>().unsaved.contains_key(&id) {
        world.resource_scope(|world, chat: Mut<Chat>| {
            world.resource::<Requests>().unsaved[&id].persist(
                id,
                &world.resource::<Records>().sessions,
                chat,
            )
        })?;
        world.resource_mut::<Requests>().unsaved.remove(&id);
    }
    Ok(())
}

pub(super) fn start(world: &mut World, session: Arc<Session>) {
    world
        .resource_mut::<crate::history::History>()
        .record(session.as_ref().into());
    let id = session.id;
    let turn = session
        .turns
        .len()
        .checked_sub(1)
        .unwrap_or_else(|| panic!("Accepted session {id} has no turns"));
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
        Err(reason) => {
            let finished = Finished {
                turn,
                assistant: String::new(),
                status: ReplyStatus::Failed(reason.to_string()),
            };
            world.resource_scope(|world, mut requests: Mut<Requests>| {
                world.resource_scope(|world, chat: Mut<Chat>| {
                    finish(
                        id,
                        finished,
                        &mut requests,
                        &world.resource::<Records>().sessions,
                        chat,
                    );
                });
            });
        }
    }
}

fn finish(
    id: SessionId,
    result: Finished,
    requests: &mut Requests,
    store: &SessionStore,
    mut chat: Mut<Chat>,
) -> bool {
    if let Err(reason) = result.persist(id, store, chat.reborrow()) {
        tracing::error!(session = %id, error = %reason, "保存回复失败");
        chat.feedback = format!("无法保存会话 {id} 的回复：{reason}");
        requests.unsaved.insert(id, result);
        return false;
    }
    true
}

pub(super) fn receive(
    mut events: MessageReader<AgentMessage>,
    mut unread: ResMut<crate::history::Unread>,
    mut requests: ResMut<Requests>,
    records: Res<Records>,
    mut chat: ResMut<Chat>,
) {
    for event in events.read() {
        if let ConnectionEvent::ChatProgress {
            session_id,
            operation_id,
            assistant,
        } = &event.0
        {
            if let Some(active) = requests.active.get_mut(session_id)
                && active.operation == *operation_id
            {
                active.assistant.clone_from(assistant);
            }
            continue;
        }
        let ConnectionEvent::ChatFinished {
            session_id,
            operation_id,
            assistant,
            status,
        } = &event.0
        else {
            continue;
        };
        if requests.operation(*session_id) != Some(*operation_id) {
            continue;
        }
        let active = requests
            .active
            .remove(session_id)
            .unwrap_or_else(|| panic!("Matched operation {operation_id} disappeared"));
        let background_completion = *status == ReplyStatus::Completed
            && chat
                .session()
                .is_none_or(|session| session.id != *session_id);
        let saved = finish(
            *session_id,
            Finished {
                turn: active.turn,
                assistant: assistant.clone(),
                status: status.clone(),
            },
            &mut requests,
            &records.sessions,
            chat.reborrow(),
        );
        if saved && background_completion {
            unread.mark(*session_id);
        }
    }
}
