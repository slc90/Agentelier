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

pub(super) fn start(world: &mut World, mut session: Session) {
    world
        .resource_mut::<crate::history::History>()
        .record(&session);
    let id = session.id;
    let turn = session.turns.len();
    let result = world.resource::<AgentHost>().reply(session.clone());
    let mut feedback = String::new();
    if let Err(error) = result {
        session
            .turns
            .last_mut()
            .unwrap_or_else(|| panic!("Empty accepted session"))
            .reply = Some(Err(error.to_string()));
        if let Err(error) = world.resource::<Records>().sessions.save(&session) {
            feedback = format!("无法保存会话 {id} 的回复：{error}");
            world
                .resource_mut::<Requests>()
                .unsaved
                .insert(id, session.clone());
        }
    } else {
        let mut requests = world.resource_mut::<Requests>();
        requests.unsaved.remove(&id);
        assert!(
            requests.active.insert(id, turn).is_none(),
            "Two concurrent requests for session {id}"
        );
    }
    *world.resource_mut::<Chat>() = Chat {
        active: Some(session),
        feedback,
        ..default()
    };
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
            .active
            .as_ref()
            .is_some_and(|current| current.id == session.id)
        {
            chat.active = Some(session.clone());
        }
    }
}
