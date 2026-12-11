use crate::{Chat, selection, titles};
use agentelier_bridge_connection::{ChatEvent, ConnectionEvent};
use agentelier_ui_agent_host::{AgentHost, AgentMessage, ImageEditQueued};
use agentelier_ui_chat_activity::{ChatActivity, Unread};
use bevy::prelude::*;
use std::sync::Arc;

pub(super) fn refresh_background(host: Res<AgentHost>, mut activity: ResMut<ChatActivity>) {
    let sessions = host.busy_sessions();
    if &sessions != activity.background() {
        activity.set_background(sessions);
    }
}

pub(super) fn receive(
    mut events: MessageReader<AgentMessage>,
    mut edits: MessageReader<ImageEditQueued>,
    mut activity: ResMut<ChatActivity>,
    chat: Res<Chat>,
    mut unread: ResMut<Unread>,
    mut commands: Commands,
) {
    let selected = chat.session().map(|session| session.id);
    for edit in edits.read() {
        activity.submit(edit.session, edit.user.clone());
    }
    for event in events.read() {
        let ConnectionEvent::Chat(event) = &event.0 else {
            continue;
        };
        activity.apply(event, selected, &mut unread);
        if let ChatEvent::BackgroundStopUnconfirmed { session, reason } = event {
            let session = *session;
            let reason = reason.clone();
            commands.queue(move |world: &mut World| {
                let mut chat = world.resource_mut::<Chat>();
                if chat.session().is_some_and(|current| current.id == session) {
                    chat.set_feedback(reason);
                }
            });
        }
        let (session, name) = match event {
            ChatEvent::Accepted { session, first, .. } => (session, *first),
            ChatEvent::SessionUpdated { session }
            | ChatEvent::ResponseRecorded { session, .. }
            | ChatEvent::Finished { session, .. } => (session, false),
            _ => continue,
        };
        let session = Arc::clone(session);
        commands.queue(move |world: &mut World| {
            if name {
                titles::start(world, &session);
            }
            selection::record_snapshot(world, session);
        });
    }
}
