use crate::{composer_entity, prepare, submit};
use agentelier_bridge_connection::{ContextPhase, ProjectId, ReplyStatus, SendRestriction};
use agentelier_ui_agent_host::brp::SelectionView;
use agentelier_ui_chat_activity::{ChatActivity, Unread};
use agentelier_ui_chat_session::{Chat, ChatState, NamingRequests};
use agentelier_ui_chat_session::{History, Records};
use agentelier_ui_runtime::brp::{BrpError, Request, register_method, track_named_entities};
use bevy::prelude::*;
use bevy_widgetry::text_field::WidgetryTextFieldHeadless;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub(super) fn install(app: &mut App) {
    track_named_entities(
        app,
        "chat",
        &[
            ("NewChat", "new"),
            ("ChatComposer", "composer"),
            ("ChatTranscript", "transcript"),
            ("ChatModelFooter", "footer"),
            ("ChatDraftDirectory", "draft.directory"),
            ("ChatFixedDirectory", "session.directory"),
            ("ChatFeedback", "feedback"),
            ("RecentChats", "recent.toggle"),
            ("RecentChatList", "recent.list"),
        ],
    );
    register_method(
        app,
        "chat_prepare",
        "Start a new chat draft in the specified project or independently using the effective defaults.",
        new_chat,
    );
    register_method(
        app,
        "chat_submit",
        "Submit the current message through the composer.",
        send,
    );
    register_method(
        app,
        "chat_stop",
        "Stop the active reply in the open session.",
        stop,
    );
    register_method(
        app,
        "chat_state",
        "Read the current chat selection and composer contents.",
        state,
    );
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
    records: Res<Records>,
) -> Result<Option<ContextView>, BrpError> {
    let status = host
        .session_context(records.sessions(), params?.id)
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
        },
        send_restriction: status
            .send_restriction
            .map(|restriction| match restriction {
                SendRestriction::ContextAtCapacity => "context_at_capacity",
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
    naming_operation_id: Option<u64>,
    unread: bool,
}

fn open(In(params): Request<SessionParams>, world: &mut World) -> Result<bool, BrpError> {
    Ok(agentelier_ui_chat_session::open(world, params?.id))
}

fn archive(In(params): Request<SessionParams>, world: &mut World) -> Result<bool, BrpError> {
    Ok(crate::history::archive(world, params?.id))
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
            waiting: requests.is_active(entry.id),
            naming_operation_id: naming.operation(entry.id),
            unread: unread.contains(entry.id),
        })
        .collect())
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PrepareParams {
    #[schemars(with = "Option<String>")]
    project_id: Option<ProjectId>,
}

fn new_chat(In(params): Request<PrepareParams>, world: &mut World) -> Result<bool, BrpError> {
    Ok(prepare(world, params?.project_id))
}
fn send(In(params): Request, world: &mut World) -> Result<bool, BrpError> {
    params?;
    Ok(submit(world))
}

#[derive(Serialize, JsonSchema)]
struct View {
    session: Option<String>,
    project_id: Option<String>,
    draft_directory: Option<std::path::PathBuf>,
    read_only: bool,
    turns: usize,
    status: Option<&'static str>,
    waiting: bool,
    operation_id: Option<u64>,
    response_id: Option<String>,
    pending_message_ids: Vec<String>,
    assistant: Option<String>,
    reply: Option<Result<String, String>>,
    selection: Option<SelectionView>,
    draft: String,
    feedback: String,
}

fn state(In(params): Request, world: &mut World) -> Result<View, BrpError> {
    params?;
    let draft = match composer_entity(world) {
        Some(field) => WidgetryTextFieldHeadless::text(world, field).map_err(BrpError::internal)?,
        None => String::new(),
    };
    let chat = world.resource::<Chat>();
    let session = chat.session();
    let (project_id, draft_directory) = match chat.state() {
        ChatState::Preparing {
            project_id,
            directory,
            ..
        } => (*project_id, directory.clone()),
        ChatState::Open(_) => {
            let open = chat
                .session()
                .unwrap_or_else(|| panic!("Missing open session"));
            (open.project_id, open.directory.clone())
        }
    };
    let requests = world.resource::<ChatActivity>();
    let last = session.and_then(|s| {
        let turn = s.turns.last()?;
        Some(requests.displayed(s.id, turn))
    });
    Ok(View {
        session: session.map(|session| session.id.to_string()),
        project_id: project_id.map(|id| id.to_string()),
        draft_directory,
        read_only: session.is_some(),
        waiting: session.is_some_and(|s| requests.is_active(s.id)),
        assistant: last.map(|(_, assistant)| assistant.to_owned()),
        operation_id: session.and_then(|s| requests.operation(s.id)),
        response_id: session
            .and_then(|s| requests.response(s.id, s.turns.last()?.id))
            .map(|(id, _)| id.to_string()),
        pending_message_ids: session
            .into_iter()
            .flat_map(|s| requests.pending(s.id))
            .map(|user| user.id.to_string())
            .collect(),
        reply: last.and_then(|(status, assistant)| match status {
            ReplyStatus::Completed => Some(Ok(assistant.to_owned())),
            ReplyStatus::Failed(reason) => Some(Err(reason.clone())),
            ReplyStatus::Interrupted | ReplyStatus::Stopped | ReplyStatus::Pending => None,
        }),
        status: last.map(|(status, _)| match status {
            ReplyStatus::Pending => "pending",
            ReplyStatus::Completed => "completed",
            ReplyStatus::Failed(_) => "failed",
            ReplyStatus::Stopped => "stopped",
            ReplyStatus::Interrupted => "interrupted",
        }),
        turns: session.map_or(0, |session| session.turns.len()),
        selection: chat.selection().map(SelectionView::from),
        draft,
        feedback: chat.feedback().to_owned(),
    })
}

fn stop(
    In(params): Request,
    chat: Res<Chat>,
    requests: Res<ChatActivity>,
    host: Res<agentelier_ui_agent_host::AgentHost>,
) -> Result<bool, BrpError> {
    params?;
    Ok(crate::composer::stop(&chat, &requests, &host))
}

#[derive(Serialize, JsonSchema)]
struct ReplyMotionView {
    entity: u64,
    action: &'static str,
    frame: Option<usize>,
}

pub(super) fn install_reply_motion(app: &mut App) {
    register_method(
        app,
        "chat_reply_motion",
        "Read the current assistant reply animation and its atlas frame.",
        reply_motion,
    );
    register_method(
        app,
        "chat_compaction_motion",
        "Read visible context-compaction animations with session, turn and request IDs.",
        compaction_motion,
    );
}

type MotionQuery<'world, 'state> = Query<
    'world,
    'state,
    (
        Entity,
        &'static crate::assistant::ReplyMotion,
        &'static agentelier_ui_shell::sprite_animation::SpriteAnimation,
        &'static Node,
    ),
>;

fn reply_motion(
    In(params): Request,
    replies: MotionQuery,
) -> Result<Option<ReplyMotionView>, BrpError> {
    params?;
    Ok(replies.iter().find_map(|(entity, reply, animation, node)| {
        if node.display == Display::None
            || !matches!(
                reply.target,
                agentelier_ui_chat_activity::MotionTarget::Reply(_)
            )
        {
            return None;
        }
        Some(ReplyMotionView {
            entity: entity.to_bits(),
            action: reply.action()?,
            frame: animation.frame(),
        })
    }))
}

#[derive(Serialize, JsonSchema)]
struct CompactionMotionView {
    entity: u64,
    session: String,
    turn: String,
    compaction: String,
    action: &'static str,
    frame: Option<usize>,
    scatter_frame: Option<usize>,
}

fn compaction_motion(
    In(params): Request,
    motions: MotionQuery,
    children: Query<&Children>,
    scatter: Query<
        &agentelier_ui_shell::sprite_animation::SpriteAnimation,
        With<crate::assistant::CompactionScatter>,
    >,
) -> Result<Vec<CompactionMotionView>, BrpError> {
    params?;
    Ok(motions
        .iter()
        .filter_map(|(entity, motion, animation, node)| {
            let agentelier_ui_chat_activity::MotionTarget::Compaction(target) = motion.target
            else {
                return None;
            };
            if node.display == Display::None {
                return None;
            }
            Some(CompactionMotionView {
                entity: entity.to_bits(),
                session: target.session.to_string(),
                turn: target.turn.to_string(),
                compaction: target.id.to_string(),
                action: motion.action()?,
                frame: animation.frame(),
                scatter_frame: children
                    .get(entity)
                    .ok()
                    .and_then(|children| children.first())
                    .and_then(|layer| scatter.get(*layer).ok())
                    .and_then(agentelier_ui_shell::sprite_animation::SpriteAnimation::frame),
            })
        })
        .collect())
}
