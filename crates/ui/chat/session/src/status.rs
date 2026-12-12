use crate::Chat;
use agentelier_bridge_connection::{ChatChannel, HistoryMessage};
use agentelier_ui_agent_host::{AgentHost, CodexUsageCache, ModelDirectory};
use bevy::{prelude::*, window::RequestRedraw};

pub struct StatusReport {
    channel: ChatChannel,
    pub tokens: ContextTokens,
    pub effective_capacity: Option<u64>,
}

impl StatusReport {
    pub fn shows_codex_usage(&self) -> bool {
        self.channel == ChatChannel::Codex
    }
}

#[derive(Clone, Copy)]
pub enum ContextTokens {
    Draft,
    Unavailable,
    Current(u64),
    LastRequest(u64),
}

pub fn show_status(world: &mut World) {
    let chat = world.resource::<Chat>();
    let host = world.resource::<AgentHost>();
    let session = chat.session();
    let tokens = session.map_or(ContextTokens::Draft, |session| {
        let status = host
            .session_context(session.id)
            .unwrap_or_else(|error| panic!("Cannot read context for {}: {error}", session.id));
        if let Some(current) = status.and_then(|status| status.current_tokens) {
            return ContextTokens::Current(current);
        }
        session
            .turns
            .iter()
            .rev()
            .flat_map(|turn| turn.messages.iter().rev())
            .find_map(|entry| match entry {
                HistoryMessage::Assistant(reply) => reply
                    .usage()
                    .map(|usage| ContextTokens::LastRequest(usage.total_tokens)),
                _ => None,
            })
            .unwrap_or(ContextTokens::Unavailable)
    });
    let effective_capacity = match world.resource::<ModelDirectory>() {
        ModelDirectory::Ready(models) => chat.selection().and_then(|selection| {
            models
                .iter()
                .find(|model| model.id == selection.model)
                .map(|model| model.capacity().effective)
        }),
        _ => None,
    };
    let report = StatusReport {
        channel: chat.channel(),
        tokens,
        effective_capacity,
    };
    tracing::info!(session = ?session.map(|session| session.id), channel = ?report.channel, "已打开聊天状态");
    if report.shows_codex_usage() {
        world.resource_scope(|world, mut cache: Mut<CodexUsageCache>| {
            cache.refresh(world.resource::<AgentHost>());
        });
    }
    world.resource_mut::<Chat>().set_status(report);
    world.write_message(RequestRedraw);
}
