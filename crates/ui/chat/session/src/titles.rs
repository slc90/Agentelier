use crate::{Chat, Records, selection};
use agentelier_bridge_connection::{ConnectionEvent, Session, SessionId};
use agentelier_ui_agent_host::{AgentHost, AgentMessage};
use bevy::prelude::*;
use std::collections::HashMap;

#[derive(Default, Resource)]
pub struct NamingRequests(HashMap<SessionId, u64>);

impl NamingRequests {
    pub fn operation(&self, id: SessionId) -> Option<u64> {
        self.0.get(&id).copied()
    }
}

pub(super) fn start(world: &mut World, session: &Session) {
    let id = session.id;
    let first = session
        .turns
        .iter()
        .find_map(|turn| turn.first_user())
        .unwrap_or_else(|| panic!("Missing first accepted user message for {id}"));
    if first.text.trim().is_empty()
        && (!first.screenshots.is_empty()
            || !first.documents.is_empty()
            || !first.audios.is_empty())
    {
        return;
    }
    match world.resource::<AgentHost>().name_session(
        id,
        session.channel,
        session.selection.model.clone(),
        first.text.clone(),
    ) {
        Ok(operation) => {
            let previous = world
                .resource_mut::<NamingRequests>()
                .0
                .insert(id, operation);
            assert!(
                previous.is_none(),
                "Duplicate naming request for session {id}"
            );
            tracing::info!(session = %id, operation, channel = ?session.channel, "已提交会话命名请求");
        }
        Err(reason) => tracing::error!(session = %id, error = %reason, "无法提交会话命名请求"),
    }
}

pub(crate) fn receive(
    mut events: MessageReader<AgentMessage>,
    mut requests: ResMut<NamingRequests>,
    mut commands: Commands,
) {
    for event in events.read() {
        let ConnectionEvent::SessionNamed {
            session_id,
            operation_id,
            result,
        } = &event.0
        else {
            continue;
        };
        let id = *session_id;
        if requests.operation(id) != Some(*operation_id) {
            continue;
        }
        requests.0.remove(&id);
        match result {
            Ok(candidate) => {
                let candidate = candidate.clone();
                commands.queue(move |world: &mut World| {
                    match world.resource::<Records>().sessions().apply_model_name(id, &candidate) {
                        Ok(Some(session)) => {
                            selection::record_saved(world, session);
                            tracing::info!(session = %id, "已保存模型生成的会话名称");
                        }
                        Ok(None) => tracing::debug!(session = %id, "会话已移除或已有正式名称"),
                        Err(reason) => {
                            tracing::error!(session = %id, error = %reason, "保存模型生成的会话名称失败");
                            world.resource_mut::<Chat>().set_feedback(format!("无法保存会话 {id} 的名称：{reason}"));
                        }
                    }
                });
            }
            Err(reason) => {
                tracing::error!(session = %id, %operation_id, error = %reason, "会话命名失败")
            }
        }
    }
}
