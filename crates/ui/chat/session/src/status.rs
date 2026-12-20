use crate::Chat;
use agentelier_bridge_connection::{ChatChannel, HistoryMessage};
use agentelier_ui_agent_host::{AgentHost, CodexUsageCache, ModelDirectory};
use bevy::{prelude::*, window::RequestRedraw};

pub struct StatusReport {
    channel: ChatChannel,
    pub tokens: ContextTokens,
    pub input_cache: InputCache,
    pub effective_capacity: Option<u64>,
}

#[derive(Default)]
pub struct InputCache {
    pub last: Option<CacheTokens>,
    pub session: CacheTokens,
    pub samples: usize,
    pub requests: usize,
}

#[derive(Default)]
pub struct CacheTokens {
    pub cached: u64,
    pub input: u64,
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
    let mut last_usage = None;
    let mut input_cache = InputCache::default();
    for turn in session.into_iter().flat_map(|session| &session.turns) {
        for entry in &turn.messages {
            let HistoryMessage::Assistant(reply) = entry else {
                continue;
            };
            let Some(usage) = reply.usage() else { continue };
            last_usage = Some(usage);
            input_cache.requests += 1;
            let input = usage.input_tokens;
            input_cache.last = usage
                .cached_input_tokens
                .filter(|&cached| input > 0 && cached <= input)
                .map(|cached| CacheTokens { cached, input });
            if let Some(last) = &input_cache.last {
                input_cache.samples += 1;
                input_cache.session.cached += last.cached;
                input_cache.session.input += last.input;
            }
        }
    }
    let tokens = session.map_or(ContextTokens::Draft, |session| {
        let status = host
            .session_context(session.id)
            .unwrap_or_else(|error| panic!("Cannot read context for {}: {error}", session.id));
        if let Some(current) = status.and_then(|status| status.current_tokens) {
            return ContextTokens::Current(current);
        }
        last_usage
            .map(|usage| ContextTokens::LastRequest(usage.total_tokens))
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
        input_cache,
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
