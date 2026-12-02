use crate::{Chat, Records};
use agentelier_bridge_connection::{ConnectionEvent, Session, SessionId};
use agentelier_ui_runtime::{AgentHost, AgentMessage};
use bevy::prelude::*;
use std::collections::HashMap;

#[derive(Resource, Default)]
pub(super) struct Requests {
    active: HashMap<SessionId, usize>,
    pub(super) unsaved: HashMap<SessionId, Session>,
}

impl Requests {
    pub(super) fn contains(&self, id: SessionId) -> bool {
        self.active.contains_key(&id)
    }
}

pub(super) fn start(world: &mut World, session: Session) {
    world
        .resource_mut::<crate::history::History>()
        .record(&session);
    let id = session.id;
    let turn = session.turns.len();
    *world.resource_mut::<Chat>() = Chat::opened(session.clone());
    if let Err(error) = world.resource::<AgentHost>().reply(session) {
        world.resource_scope(|world, mut chat: Mut<Chat>| {
            let crate::ChatState::Open(session) = &mut chat.state else {
                unreachable!("Accepted session {id} is missing");
            };
            session
                .turns
                .last_mut()
                .unwrap_or_else(|| panic!("Empty accepted session"))
                .reply = Some(Err(error.to_string()));
            if let Err(error) = world.resource::<Records>().sessions.save(session) {
                world
                    .resource_mut::<Requests>()
                    .unsaved
                    .insert(id, session.clone());
                chat.feedback = format!("无法保存会话 {id} 的回复：{error}");
            }
        });
    } else {
        let mut requests = world.resource_mut::<Requests>();
        requests.unsaved.remove(&id);
        assert!(
            requests.active.insert(id, turn).is_none(),
            "Two concurrent requests for session {id}"
        );
    }
}

pub(super) fn receive(
    mut events: MessageReader<AgentMessage>,
    mut requests: ResMut<Requests>,
    records: Res<Records>,
    mut chat: ResMut<Chat>,
) {
    for event in events.read() {
        let ConnectionEvent::ChatFinished(session) = &event.0 else {
            continue;
        };
        assert_eq!(
            requests.active.remove(&session.id),
            Some(session.turns.len()),
            "Unexpected model reply for session {}",
            session.id
        );
        if let Err(error) = records.sessions.save(session) {
            chat.feedback = format!("无法保存会话 {} 的回复：{error}", session.id);
            requests.unsaved.insert(session.id, session.clone());
        }
        if chat
            .session()
            .is_some_and(|current| current.id == session.id)
        {
            chat.state = crate::ChatState::Open(session.clone());
        }
    }
}
