use crate::composer::{composer_entity, send_draft, stop as stop_reply};
use agentelier_bridge_connection::{ProjectId, ReplyStatus};
use agentelier_ui_agent_host::{AgentHost, brp::SelectionView};
use agentelier_ui_chat_activity::ChatActivity;
use agentelier_ui_chat_session::{Chat, ChatState, prepare};
use agentelier_ui_runtime::brp::{BrpError, Request, register_method, track_named_entities};
use bevy::prelude::*;
use bevy_widgetry::text_field::WidgetryTextFieldHeadless;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub(crate) fn install(app: &mut App) {
    track_named_entities(
        app,
        "chat",
        &[
            ("ChatComposer", "composer"),
            ("ChatModelFooter", "footer"),
            ("ChatDraftDirectory", "draft.directory"),
            ("ChatFixedDirectory", "session.directory"),
            ("ChatSessionTitle", "session.title"),
            ("ChatFeedback", "feedback"),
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
    Ok(send_draft(world))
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
    host: Res<AgentHost>,
) -> Result<bool, BrpError> {
    params?;
    Ok(stop_reply(&chat, &requests, &host))
}
