use crate::{
    attachments::{AttachmentAction, edit_attachment},
    completion::{CompletionKind, ComposerCompletion},
    composer::{composer_entity, send_draft, send_draft_with, stop as stop_reply},
    draft_history::DraftHistory,
};
use agentelier_bridge_connection::{AssistantMessage, ChatChannel, ProjectId, ReplyStatus};
use agentelier_ui_agent_host::{AgentHost, ModelDirectory, ModelEdit, brp::SelectionView};
use agentelier_ui_chat_activity::ChatActivity;
use agentelier_ui_chat_session::{Chat, ChatState, DraftAttachments, prepare};
use agentelier_ui_runtime::brp::{BrpError, Request, register_method, track_named_entities};
use bevy::{prelude::*, text::TextReadWriteMode, ui::InteractionDisabled};
use bevy_widgetry::text_field::WidgetryTextFieldHeadless;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub(crate) fn install(app: &mut App) {
    track_named_entities(
        app,
        "chat",
        &[
            ("ChatComposer", "composer"),
            ("ChatQuestions", "questions"),
            ("ChatDraftScreenshots", "draft.screenshots"),
            ("ChatModelFooter", "footer"),
            ("ChatDraftDirectory", "draft.directory"),
            ("ChatFixedDirectory", "session.directory"),
            ("ChatSessionTitle", "session.title"),
            ("ChatFeedback", "feedback"),
        ],
    );
    app.add_systems(Update, register_question_cords);
    register_method(
        app,
        "chat_insert_sticker",
        "Insert a visible sticker choice in the current picker mode.",
        |In(params): Request<StickerTarget>, world: &mut World| -> Result<bool, BrpError> {
            Ok(Entity::try_from_bits(params?.entity)
                .is_some_and(|entity| crate::stickers::insert(world, entity)))
        },
    );
    register_method(
        app,
        "chat_question_action",
        "Act on a question card by entity. Choose uses a zero-based option index.",
        question_action,
    );
    register_method(
        app,
        "chat_questions",
        "Inspect mounted questions and their answers.",
        questions,
    );
    register_method(
        app,
        "chat_remove_screenshot",
        "Remove one screenshot by its draft ID.",
        |In(params): Request<AttachmentId>, world: &mut World| -> Result<bool, BrpError> {
            Ok(uuid::Uuid::parse_str(&params?.id)
                .is_ok_and(|id| edit_attachment(world, id, AttachmentAction::Remove)))
        },
    );
    register_method(
        app,
        "chat_remove_document",
        "Remove a file attachment from the draft by ID.",
        |In(params): Request<AttachmentId>, world: &mut World| -> Result<bool, BrpError> {
            Ok(uuid::Uuid::parse_str(&params?.id)
                .is_ok_and(|id| edit_attachment(world, id, AttachmentAction::Remove)))
        },
    );
    register_method(
        app,
        "chat_document_path",
        "Replace a draft file with its original absolute path as editable text.",
        |In(params): Request<AttachmentId>, world: &mut World| -> Result<bool, BrpError> {
            Ok(uuid::Uuid::parse_str(&params?.id)
                .is_ok_and(|id| edit_attachment(world, id, AttachmentAction::Path)))
        },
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
        "chat_compact",
        "Submit the current draft in an existing session, including a running turn. Compact at the next request boundary before accepting the draft.",
        compact_and_send,
    );
    register_method(
        app,
        "chat_stop",
        "Stop the foreground reply and background work in the open session.",
        stop,
    );
    register_method(
        app,
        "chat_undo",
        "Undo one edit of the current chat draft and restore its text, selection, attachments and file references.",
        undo,
    );
    register_method(
        app,
        "chat_state",
        "Read the current chat selection and composer contents.",
        state,
    );
    register_method(
        app,
        "chat_set_channel",
        "Select codex or api for the current new chat before its first message.",
        |In(params): Request<ChannelEdit>, world: &mut World| -> Result<bool, BrpError> {
            let channel = match params?.channel {
                Channel::Codex => ChatChannel::Codex,
                Channel::Api => ChatChannel::Api,
            };
            Ok(crate::panel::apply_channel(world, channel))
        },
    );
    register_method(
        app,
        "chat_set_subagent_selection",
        "Change the subagent model or reasoning effort for new agents in the current Ultra chat.",
        set_subagent_selection,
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

#[derive(Deserialize, JsonSchema)]
struct StickerTarget {
    entity: u64,
}

#[derive(Deserialize, JsonSchema)]
struct AttachmentId {
    id: String,
}

#[derive(Serialize, JsonSchema)]
struct DraftFileView {
    kind: &'static str,
    id: String,
    filename: String,
    bytes: usize,
    state: &'static str,
}

fn send(In(params): Request, world: &mut World) -> Result<bool, BrpError> {
    params?;
    Ok(send_draft(world))
}

fn undo(In(params): Request, world: &mut World) -> Result<bool, BrpError> {
    params?;
    let Some(field) = composer_entity(world) else {
        return Ok(false);
    };
    let editor_entity =
        WidgetryTextFieldHeadless::editor_entity(world, field).map_err(BrpError::internal)?;
    if world.get::<InteractionDisabled>(field).is_some()
        || world.get::<InteractionDisabled>(editor_entity).is_some()
        || world.get::<TextReadWriteMode>(editor_entity) != Some(&TextReadWriteMode::Editable)
    {
        return Ok(false);
    }
    world.resource_scope(|world, mut history: Mut<DraftHistory>| {
        let editor = WidgetryTextFieldHeadless::editor(world, field).map_err(BrpError::internal)?;
        Ok(history.request_undo(editor))
    })
}

#[derive(Deserialize, JsonSchema)]
struct ChannelEdit {
    channel: Channel,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Channel {
    Codex,
    Api,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum SubagentEdit {
    Model(String),
    Effort(String),
}

fn set_subagent_selection(
    In(params): Request<SubagentEdit>,
    world: &mut World,
) -> Result<bool, BrpError> {
    let params = params?;
    let edit = match &params {
        SubagentEdit::Model(model) => ModelEdit::SubagentModel(model),
        SubagentEdit::Effort(effort) => ModelEdit::SubagentEffort(effort),
    };
    let ModelDirectory::Ready(models) = world.resource::<ModelDirectory>() else {
        return Ok(false);
    };
    let selection = world
        .resource::<Chat>()
        .selection()
        .and_then(|current| current.edited(models, edit));
    Ok(selection.is_some_and(|selection| crate::panel::apply_selection(world, selection)))
}

fn compact_and_send(In(params): Request, world: &mut World) -> Result<bool, BrpError> {
    params?;
    if world.resource::<Chat>().session().is_none() {
        return Ok(false);
    }
    Ok(send_draft_with(world, AgentHost::submit_compacting_chat))
}

#[derive(Serialize, JsonSchema)]
struct View {
    session: Option<String>,
    project_id: Option<String>,
    draft_directory: Option<std::path::PathBuf>,
    channel: &'static str,
    read_only: bool,
    turns: usize,
    status: Option<&'static str>,
    reconnect_notice: Option<String>,
    waiting: bool,
    operation_id: Option<u64>,
    response_id: Option<String>,
    pending_message_ids: Vec<String>,
    responses: Vec<ResponseView>,
    assistant: Option<String>,
    reply: Option<Result<String, String>>,
    selection: Option<SelectionView>,
    subagent_selection: Option<SubagentView>,
    draft: String,
    draft_screenshots: Vec<String>,
    inline_stickers: Vec<(String, usize)>,
    draft_documents: Vec<DraftFileView>,
    selection_anchor_byte: Option<usize>,
    caret_byte: Option<usize>,
    can_undo: bool,
    file_references: Vec<FileReferenceView>,
    skill_completion: Option<CompletionView>,
    mcp_completion: Option<CompletionView>,
    file_completion: Option<CompletionView>,
    command_completion: Option<CompletionView>,
    file_search: Option<FileSearchView>,
    feedback: String,
}

#[derive(Serialize, JsonSchema)]
struct SubagentView {
    model: String,
    effort: String,
}

#[derive(Serialize, JsonSchema)]
struct FileReferenceView {
    relative_path: String,
    directory: std::path::PathBuf,
    start_byte: usize,
    end_byte: usize,
}

#[derive(Serialize, JsonSchema)]
struct FileSearchView {
    showing_cache: bool,
    complete: bool,
}

#[derive(Serialize, JsonSchema)]
struct CompletionView {
    query: String,
    names: Vec<String>,
    selected: String,
}

#[derive(Serialize, JsonSchema)]
struct ResponseView {
    id: String,
    active: bool,
    messages: Vec<MessageView>,
}

#[derive(Serialize, JsonSchema)]
struct MessageView {
    output_index: Option<usize>,
    phase: Option<&'static str>,
    text: String,
}

impl ResponseView {
    fn new(id: impl ToString, active: bool, messages: &[AssistantMessage]) -> Self {
        Self {
            id: id.to_string(),
            active,
            messages: messages
                .iter()
                .map(|message| MessageView {
                    output_index: message.output_index,
                    phase: message.phase.map(|phase| phase.as_str()),
                    text: message.text.clone(),
                })
                .collect(),
        }
    }
}

fn state(In(params): Request, world: &mut World) -> Result<View, BrpError> {
    params?;
    let (draft, selection_anchor_byte, caret_byte) = match composer_entity(world) {
        Some(field) => {
            let editor =
                WidgetryTextFieldHeadless::editor(world, field).map_err(BrpError::internal)?;
            let selection = editor.editor().raw_selection();
            (
                editor.value().to_string(),
                Some(selection.anchor().index()),
                Some(selection.focus().index()),
            )
        }
        None => (String::new(), None, None),
    };
    let completion =
        world
            .resource::<ComposerCompletion>()
            .choices()
            .map(|(kind, query, names, selected)| {
                (
                    kind,
                    CompletionView {
                        query: query.to_owned(),
                        names,
                        selected: selected.to_owned(),
                    },
                )
            });
    let (skill_completion, mcp_completion, file_completion, command_completion) = match completion {
        Some((CompletionKind::Skill, view)) => (Some(view), None, None, None),
        Some((CompletionKind::Mcp, view)) => (None, Some(view), None, None),
        Some((CompletionKind::File, view)) => (None, None, Some(view), None),
        Some((CompletionKind::Command, view)) => (None, None, None, Some(view)),
        None => (None, None, None, None),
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
    let mut responses = Vec::new();
    if let Some(open) = session
        && let Some(turn) = open.turns.last()
    {
        for entry in &turn.messages {
            if let agentelier_bridge_connection::HistoryMessage::Assistant(reply) = entry {
                responses.push(ResponseView::new(reply.id, false, &reply.messages()));
            }
        }
        if let Some((id, messages)) = requests.response_messages(open.id, turn.id) {
            responses.push(ResponseView::new(id, true, messages));
        }
    }
    Ok(View {
        session: session.map(|session| session.id.to_string()),
        project_id: project_id.map(|id| id.to_string()),
        draft_directory,
        channel: match chat.channel() {
            ChatChannel::Codex => "codex",
            ChatChannel::Api => "api",
        },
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
        responses,
        reply: last.and_then(|(status, assistant)| match status {
            ReplyStatus::Completed => Some(Ok(assistant.to_owned())),
            ReplyStatus::Failed(reason) => Some(Err(reason.clone())),
            ReplyStatus::Interrupted | ReplyStatus::Stopped | ReplyStatus::Pending => None,
        }),
        reconnect_notice: session
            .and_then(|s| requests.reconnect_notice(s.id))
            .map(str::to_owned),
        status: last.map(|(status, _)| match status {
            ReplyStatus::Pending => "pending",
            ReplyStatus::Completed => "completed",
            ReplyStatus::Failed(_) => "failed",
            ReplyStatus::Stopped => "stopped",
            ReplyStatus::Interrupted => "interrupted",
        }),
        turns: session.map_or(0, |session| session.turns.len()),
        selection: chat.selection().map(SelectionView::from),
        subagent_selection: match world.resource::<ModelDirectory>() {
            ModelDirectory::Ready(models) => chat
                .selection()
                .and_then(|selection| selection.subagent_selection(models))
                .map(|child| SubagentView {
                    model: child.model,
                    effort: child.effort,
                }),
            _ => None,
        },
        draft,
        inline_stickers: world
            .resource::<DraftAttachments>()
            .items
            .iter()
            .filter_map(|item| {
                item.inline()
                    .map(|(image, byte)| (image.id.to_string(), byte))
            })
            .collect(),
        draft_screenshots: world
            .resource::<DraftAttachments>()
            .items
            .iter()
            .filter(|item| item.file().is_none() && item.inline().is_none())
            .map(|item| item.id().to_string())
            .collect(),
        draft_documents: world
            .resource::<DraftAttachments>()
            .files()
            .map(|file| DraftFileView {
                kind: file.kind.name(),
                id: file.id.to_string(),
                filename: file.filename.clone(),
                bytes: file.bytes,
                state: match file.data.get() {
                    None => "loading",
                    Some(Ok(_)) => "ready",
                    Some(Err(_)) => "failed",
                },
            })
            .collect(),
        selection_anchor_byte,
        caret_byte,
        can_undo: caret_byte.is_some() && world.resource::<DraftHistory>().can_undo(),
        file_references: world
            .resource::<crate::draft_files::DraftFiles>()
            .0
            .iter()
            .map(|file| FileReferenceView {
                relative_path: file.relative_path.clone(),
                directory: file.directory.clone(),
                start_byte: file.range.start,
                end_byte: file.range.end,
            })
            .collect(),
        skill_completion,
        mcp_completion,
        file_completion,
        command_completion,
        file_search: world
            .resource::<ComposerCompletion>()
            .file_search_state()
            .map(|(showing_cache, complete)| FileSearchView {
                showing_cache,
                complete,
            }),
        feedback: chat.feedback().to_owned(),
    })
}

fn stop(In(params): Request, chat: Res<Chat>, host: Res<AgentHost>) -> Result<bool, BrpError> {
    params?;
    Ok(stop_reply(&chat, &host))
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum QuestionAction {
    Toggle,
    Choose(usize),
    Back,
    Skip,
    Next,
}

#[derive(Deserialize, JsonSchema)]
struct CardAction {
    entity: u64,
    action: QuestionAction,
}

fn question_action(In(params): Request<CardAction>, world: &mut World) -> Result<bool, BrpError> {
    use agentelier_ui_question_card::{Action, QuestionCard, apply};
    let params = params?;
    let Some(entity) = Entity::try_from_bits(params.entity) else {
        return Ok(false);
    };
    if world.get::<QuestionCard>(entity).is_none()
        || !world
            .get::<InheritedVisibility>(entity)
            .is_some_and(|v| v.get())
    {
        return Ok(false);
    }
    Ok(apply(
        world,
        entity,
        match params.action {
            QuestionAction::Toggle => Action::Toggle,
            QuestionAction::Choose(i) => Action::Choose(i),
            QuestionAction::Back => Action::Back,
            QuestionAction::Skip => Action::Skip,
            QuestionAction::Next => Action::Next,
        },
    ))
}

#[derive(Serialize, JsonSchema)]
struct CardView {
    entity: u64,
    editing: bool,
    expanded: bool,
    page: usize,
    prompts: Vec<String>,
    selected: Vec<Vec<String>>,
}

fn questions(
    In(params): Request,
    cards: Query<(
        Entity,
        &agentelier_ui_question_card::QuestionCard,
        Option<&crate::questions::RequestCard>,
    )>,
    chat: Res<Chat>,
) -> Result<Vec<CardView>, BrpError> {
    params?;
    Ok(cards
        .iter()
        .filter(|(_, _, request)| {
            request.is_none_or(|r| chat.session().is_some_and(|s| s.id == r.session))
        })
        .map(|(entity, card, request)| CardView {
            entity: entity.to_bits(),
            editing: request.is_some(),
            expanded: card.expanded(),
            page: card.page(),
            prompts: card
                .questions()
                .questions
                .iter()
                .map(|q| q.prompt.clone())
                .collect(),
            selected: card
                .answers()
                .answers
                .iter()
                .map(|a| a.as_ref().map(|v| v.selected.clone()).unwrap_or_default())
                .collect(),
        })
        .collect())
}

fn register_question_cords(
    cords: Query<Entity, Added<agentelier_ui_question_card::PullCord>>,
    parents: Query<&ChildOf>,
    cards: Query<&crate::questions::RequestCard>,
    mut commands: Commands,
) {
    for entity in &cords {
        for ancestor in parents.iter_ancestors(entity) {
            let Ok(card) = cards.get(ancestor) else {
                continue;
            };
            let key = format!(
                "session/{}/question/{}/cord",
                card.session, card.pending.task
            );
            commands
                .entity(entity)
                .insert(agentelier_ui_runtime::brp::BrpEntity::new("chat", key));
            break;
        }
    }
}
