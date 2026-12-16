use crate::{Chat, History, NamingRequests, ReplyArtifactStateWrites};
use agentelier_bridge_connection::{ContextPhase, SendRestriction};
use agentelier_ui_chat_activity::{ChatActivity, Unread};
use agentelier_ui_runtime::brp::{BrpError, Request, register_method};
use bevy::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub(super) fn install(app: &mut App) {
    register_method(
        app,
        "chat_open",
        "Open an unarchived chat by its session UUID.",
        open,
    );
    register_method(
        app,
        "chat_archive",
        "Archive the specified session once its reply has ended.",
        archive,
    );
    register_method(
        app,
        "chat_sessions",
        "List all session summaries by most recent chat time, including project IDs and archive status.",
        sessions,
    );
    register_method(
        app,
        "chat_session_context",
        "Read model limits, current token usage, execution phase and send restriction for a session UUID.",
        context,
    );
    register_method(
        app,
        "chat_reply_state_writes",
        "Read the pending reply artifact state count and whether its write batch is in flight.",
        |In(params): Request, writes: Res<ReplyArtifactStateWrites>| {
            params?;
            let (pending, in_flight) = writes.progress();
            Ok(ReplyStateWritesView { pending, in_flight })
        },
    );
    register_method(
        app,
        "chat_loading_session",
        "Read the session UUID being loaded in the background, if any.",
        |In(params): Request, chat: Res<Chat>| {
            params?;
            Ok(chat.loading().map(|id| id.to_string()))
        },
    );
    register_method(
        app,
        "chat_session_cache",
        "List the cached full session IDs from most recently opened to least recently opened.",
        |In(params): Request, chat: Res<Chat>| {
            params?;
            Ok(chat
                .cached_ids()
                .map(|id| id.to_string())
                .collect::<Vec<_>>())
        },
    );
}

#[derive(Serialize, JsonSchema)]
struct ReplyStateWritesView {
    pending: usize,
    in_flight: bool,
}

#[derive(Deserialize, JsonSchema)]
struct SessionParams {
    #[schemars(with = "String")]
    id: agentelier_bridge_connection::SessionId,
}

#[derive(Serialize, JsonSchema)]
struct ContextView {
    model: String,
    window_capacity: Option<u64>,
    effective_capacity: Option<u64>,
    auto_compact_threshold: Option<u64>,
    current_tokens: Option<u64>,
    phase: &'static str,
    send_restriction: Option<&'static str>,
}

fn context(
    In(params): Request<SessionParams>,
    host: Res<agentelier_ui_agent_host::AgentHost>,
) -> Result<Option<ContextView>, BrpError> {
    let status = host
        .session_context(params?.id)
        .map_err(BrpError::internal)?;
    Ok(status.map(|status| ContextView {
        model: status.model,
        window_capacity: status.capacity.map(|capacity| capacity.window),
        effective_capacity: status.capacity.map(|capacity| capacity.effective),
        auto_compact_threshold: status.capacity.map(|capacity| capacity.auto_compact),
        current_tokens: status.current_tokens,
        phase: match status.phase {
            ContextPhase::Idle => "idle",
            ContextPhase::Preparing => "preparing",
            ContextPhase::Compacting => "compacting",
            ContextPhase::Responding => "responding",
            ContextPhase::UsingTools => "using_tools",
        },
        send_restriction: status
            .send_restriction
            .map(|restriction| match restriction {
                SendRestriction::ContextAtCapacity => "context_at_capacity",
                SendRestriction::UnsupportedEffort => "unsupported_effort",
            }),
    }))
}

#[derive(Serialize, JsonSchema)]
struct SessionView {
    id: String,
    project_id: Option<String>,
    title: String,
    name_source: &'static str,
    archived: bool,
    updated_at: u64,
    waiting: bool,
    failed: bool,
    naming_operation_id: Option<u64>,
    unread: bool,
}

fn open(In(params): Request<SessionParams>, world: &mut World) -> Result<bool, BrpError> {
    Ok(crate::open(world, params?.id))
}

fn archive(In(params): Request<SessionParams>, world: &mut World) -> Result<bool, BrpError> {
    Ok(crate::archive_session(world, params?.id))
}

fn sessions(
    In(params): Request,
    history: Res<History>,
    requests: Res<ChatActivity>,
    naming: Res<NamingRequests>,
    unread: Res<Unread>,
) -> Result<Vec<SessionView>, BrpError> {
    params?;
    Ok(history
        .entries()
        .iter()
        .map(|entry| SessionView {
            id: entry.id.to_string(),
            project_id: entry.project_id.map(|id| id.to_string()),
            title: entry.title.clone(),
            archived: entry.archived,
            name_source: match entry.name_source {
                agentelier_bridge_connection::NameSource::Temporary => "temporary",
                agentelier_bridge_connection::NameSource::Manual => "manual",
                agentelier_bridge_connection::NameSource::Model => "model",
            },
            updated_at: entry.updated_at,
            waiting: requests.is_working(entry.id),
            failed: entry.failed,
            naming_operation_id: naming.operation(entry.id),
            unread: unread.contains(entry.id),
        })
        .collect())
}
