use crate::{
    AgentHost, AgentHostSystems, AgentMessage, AppShutdownRequested,
    world::revisions::ReplyArtifactRevisions,
};
use agentelier_bridge_connection::{
    ChatFileQuery, ChatFileScope, ChatFileUpdate, ConnectionEvent, DoodlePreview, McpCatalog,
    MemoryEdit, MemoryJobState, MemoryScanRange, MemoryScheduleStatus, MemoryWiki, ProjectId,
    SkillCatalog, SkillLookupError, SpaceChange, SpaceQuery,
};
use agentelier_ui_runtime::brp::{BrpError, Request, register_method};
use bevy::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub(crate) fn install(app: &mut App) {
    app.init_resource::<DebugFileQuery>()
        .add_systems(Update, receive_file_query.after(AgentHostSystems));
    register_method(
        app,
        "chat_files_query",
        "Start a background file query for the given chat directory and project.",
        chat_files_query,
    );
    register_method(
        app,
        "chat_files_result",
        "Read the latest debugger file query, available paths, and whether the cache or scan supplied them.",
        chat_files_result,
    );
    register_method(
        app,
        "model_defaults",
        "Read the effective model, reasoning effort and Fast setting.",
        model_defaults,
    );
    register_method(
        app,
        "model_directory",
        "Read the shared model directory in service order.",
        model_directory,
    );
    register_method(
        app,
        "mcp_catalog",
        "Read configured MCP servers, connection state and the three capability directories.",
        mcp_catalog,
    );
    register_method(
        app,
        "space_search",
        "Browse or search personal files by path, description and tags.",
        |In(params): Request<SpaceQuery>, host: Res<AgentHost>| {
            host.running_connection()
                .map_err(BrpError::internal)?
                .space_search(params?)
                .map_err(BrpError::internal)
        },
    );
    register_method(
        app,
        "space_change",
        "Save, update, move or delete a personal file. For content use UTF-8 text or an absolute local path.",
        |In(params): Request<SpaceChange>, host: Res<AgentHost>| {
            host.running_connection()
                .map_err(BrpError::internal)?
                .space_change(params?)
                .map_err(BrpError::internal)
        },
    );
    register_method(
        app,
        "skill_catalog",
        "Read the shared local Skill entries and diagnostics, with optional lookup by name.",
        skill_catalog,
    );
    register_method(
        app,
        "resolve_skill_references",
        "Resolve explicit Skill references in message text and read their full instructions.",
        resolve_skill_references,
    );
    register_method(
        app,
        "memory_active",
        "Read the currently effective global memory topics and entries.",
        memory_active,
    );
    register_method(
        app,
        "memory_publish",
        "Publish a validated batch of global memory edits. Times use Unix milliseconds.",
        memory_publish,
    );
    register_method(
        app,
        "memory_scan",
        "Read the saved turns awaiting memory processing and their per-session byte positions.",
        memory_scan,
    );
    register_method(
        app,
        "memory_extract",
        "Extract collaboration observations from unprocessed ordinary chat rounds. Returns the start time or null when another job is running.",
        memory_extract,
    );
    register_method(
        app,
        "memory_consolidate",
        "Run one batch of long-term memory extraction, integration and publication. Returns the start time or null when another job is running.",
        memory_consolidate,
    );
    register_method(
        app,
        "memory_job_state",
        "Read the latest long-term memory background job and any extraction results.",
        memory_job_state,
    );
    register_method(
        app,
        "memory_schedule",
        "Read the age of pending memory material, next eligible time and previous batch start.",
        memory_schedule,
    );
    register_method(
        app,
        "image_edit_submit",
        "Start a text edit using a saved image in the specified source chat.",
        image_edit_submit,
    );
    register_method(
        app,
        "image_edit_status",
        "Read a submitted image edit by request UUID.",
        image_edit_status,
    );
    register_method(
        app,
        "agent_api_config",
        "Read the login directory used for OpenAI API requests.",
        api_config,
    );
    register_method(
        app,
        "doodle_show",
        "Draw one temporary click-through mark in physical screen pixels. Optional session_id links the portrait.",
        |In(params): Request<DoodleParams>, host: Res<AgentHost>| {
            let params = params?;
            host.running_connection()
                .map_err(BrpError::internal)?
                .show_doodle(params.session_id, params.mark)
                .map_err(BrpError::internal)
        },
    );
    register_method(
        app,
        "doodle_clear",
        "Clear all desktop marks and pending cues as with Ctrl+Shift+F9. Return the removed count.",
        |In(params): Request, host: Res<AgentHost>| {
            params?;
            Ok(host
                .running_connection()
                .map_err(BrpError::internal)?
                .clear_doodles())
        },
    );
    register_method(
        app,
        "doodle_state",
        "Inspect queued and visible native doodles, window styles, opacity and physical [x,y,width,height].",
        |In(params): Request, host: Res<AgentHost>| {
            params?;
            Ok(host
                .running_connection()
                .map_err(BrpError::internal)?
                .doodle_state())
        },
    );
    register_method(
        app,
        "doodle_snapshot",
        "Save a transparent PNG of the current native doodle surfaces only and return its temporary path.",
        |In(params): Request, host: Res<AgentHost>| {
            params?;
            host.running_connection()
                .map_err(BrpError::internal)?
                .doodle_snapshot()
                .map_err(BrpError::internal)
        },
    );
    register_method(
        app,
        "voice_reading",
        "Inspect a complete speak call as one utterance, including the synthesis request and original character offsets. Does not play audio.",
        |In(params): Request<VoiceReadingParams>,
         host: Res<AgentHost>,
         config: Res<agentelier_ui_config::AppConfig>| {
            let model = host
                .running_connection()
                .map_err(BrpError::internal)?
                .voice_model()
                .unwrap_or_else(|| config.voice_model());
            agentelier_bridge_connection::voice_reading(model, &params?.speech.to_string())
                .map_err(agentelier_ui_runtime::brp::invalid_params)
        },
    );
    register_method(
        app,
        "microphone_native_echo",
        "Check whether the default microphone can cancel the default speaker output using Windows AEC. Opens the stream without starting capture.",
        |In(params): Request| {
            params?;
            agentelier_bridge_connection::Microphone::native_echo_cancellation()
                .map_err(BrpError::internal)
        },
    );
    register_method(
        app,
        "voice_preview",
        "Play a local speak request through the assistant voice and replace current speech without sending a chat message.",
        |In(params): Request<VoiceReadingParams>, host: Res<AgentHost>| {
            host.running_connection()
                .map_err(BrpError::internal)?
                .voice_preview(&params?.speech.to_string())
                .map_err(agentelier_ui_runtime::brp::invalid_params)
        },
    );
    register_method(
        app,
        "voice_state",
        "Read the running assistant voice service state: disabled, starting, ready, synthesizing, playing or ducked while listening for an interruption.",
        |In(params): Request, host: Res<AgentHost>| {
            params?;
            Ok(host
                .running_connection()
                .map_err(BrpError::internal)?
                .voice_state())
        },
    );
    register_method(
        app,
        "agent_state",
        "Read the background Agent's lifecycle state.",
        agent_state,
    );
    register_method(
        app,
        "chat_reply_artifact_revisions",
        "Read the number of in-progress reply artifact definition updates.",
        |In(params): Request, revisions: Res<ReplyArtifactRevisions>| {
            params?;
            Ok(revisions.len())
        },
    );
    register_method(
        app,
        "app_close",
        "Request normal application shutdown, including background cleanup.",
        close_app,
    );
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct VoiceReadingParams {
    speech: serde_json::Value,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DoodleParams {
    #[schemars(with = "Option<String>")]
    session_id: Option<agentelier_bridge_connection::SessionId>,
    mark: DoodlePreview,
}

#[derive(Deserialize, JsonSchema)]
struct FileQueryParams {
    directory: Option<PathBuf>,
    #[schemars(with = "Option<String>")]
    project_id: Option<ProjectId>,
}

#[derive(Default, Resource)]
struct DebugFileQuery {
    query: Option<ChatFileQuery>,
    view: DebugFileView,
}

#[derive(Clone, Default, Serialize, JsonSchema)]
struct DebugFileView {
    operation_id: Option<u64>,
    paths: Option<Vec<String>>,
    cached: bool,
    batches: usize,
    complete: bool,
}

fn chat_files_query(
    In(params): Request<FileQueryParams>,
    host: Res<AgentHost>,
    mut result: ResMut<DebugFileQuery>,
) -> Result<Option<u64>, BrpError> {
    let params = params?;
    let Some(directory) = params.directory else {
        *result = DebugFileQuery {
            query: None,
            view: DebugFileView {
                paths: Some(Vec::new()),
                complete: true,
                ..default()
            },
        };
        return Ok(None);
    };
    let query = host
        .query_chat_files(ChatFileScope {
            directory,
            project_id: params.project_id,
        })
        .map_err(BrpError::internal)?;
    let id = query.id();
    *result = DebugFileQuery {
        query: Some(query),
        view: DebugFileView {
            operation_id: Some(id),
            ..default()
        },
    };
    Ok(Some(id))
}

fn receive_file_query(
    mut messages: MessageReader<AgentMessage>,
    mut result: ResMut<DebugFileQuery>,
) {
    for message in messages.read() {
        if let ConnectionEvent::ChatFilesUpdated {
            operation_id,
            update,
        } = &message.0
            && result
                .query
                .as_ref()
                .is_some_and(|query| query.id() == *operation_id)
        {
            match update {
                ChatFileUpdate::Cached(paths) => {
                    result.view.cached = true;
                    result.view.paths =
                        Some(paths.iter().map(|file| file.path.to_string()).collect());
                }
                ChatFileUpdate::Batch(paths) => {
                    result.view.batches += 1;
                    result
                        .view
                        .paths
                        .get_or_insert_default()
                        .extend(paths.iter().map(|file| file.path.to_string()));
                }
                ChatFileUpdate::Finished(paths) => {
                    result.view.complete = true;
                    result.view.paths =
                        Some(paths.iter().map(|file| file.path.to_string()).collect());
                    result.query = None;
                }
            }
        }
    }
}

fn chat_files_result(
    In(params): Request,
    result: Res<DebugFileQuery>,
) -> Result<DebugFileView, BrpError> {
    params?;
    Ok(result.view.clone())
}

fn memory_schedule(
    In(params): Request,
    host: Res<AgentHost>,
) -> Result<MemoryScheduleStatus, BrpError> {
    params?;
    Ok(host
        .running_connection()
        .map_err(BrpError::internal)?
        .memory_schedule_status())
}

fn memory_consolidate(In(params): Request, host: Res<AgentHost>) -> Result<Option<u64>, BrpError> {
    params?;
    host.running_connection()
        .map_err(BrpError::internal)?
        .consolidate_memory()
        .map_err(BrpError::internal)
}

fn memory_extract(In(params): Request, host: Res<AgentHost>) -> Result<Option<u64>, BrpError> {
    params?;
    host.running_connection()
        .map_err(BrpError::internal)?
        .extract_memory()
        .map_err(BrpError::internal)
}

fn memory_job_state(In(params): Request, host: Res<AgentHost>) -> Result<MemoryJobState, BrpError> {
    params?;
    Ok(host
        .running_connection()
        .map_err(BrpError::internal)?
        .memory_job_state())
}

fn memory_scan(
    In(params): Request,
    host: Res<AgentHost>,
) -> Result<Vec<MemoryScanRange>, BrpError> {
    params?;
    host.running_connection()
        .map_err(BrpError::internal)?
        .scan_memory()
        .map_err(BrpError::internal)
}

#[derive(Deserialize, JsonSchema)]
struct MemoryPublishParams {
    edits: Vec<MemoryEdit>,
}

fn memory_active(In(params): Request, host: Res<AgentHost>) -> Result<MemoryWiki, BrpError> {
    params?;
    host.active_memory().map_err(BrpError::internal)
}

fn memory_publish(
    In(params): Request<MemoryPublishParams>,
    host: Res<AgentHost>,
) -> Result<MemoryWiki, BrpError> {
    host.running_connection()
        .map_err(BrpError::internal)?
        .publish_memory(params?.edits)
        .map_err(BrpError::internal)
}

#[derive(Deserialize, JsonSchema)]
struct SkillCatalogParams {
    name: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct SkillCatalogView {
    entries: Vec<SkillEntryView>,
    available_names: Vec<String>,
    automatic_names: Vec<String>,
    lookup: Option<SkillLookupView>,
}

#[derive(Serialize, JsonSchema)]
struct SkillEntryView {
    directory: PathBuf,
    name: Option<String>,
    display_name: String,
    description: Option<String>,
    diagnostics: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
#[serde(tag = "status", rename_all = "snake_case")]
enum SkillLookupView {
    BuiltIn,
    Available {
        directory: PathBuf,
        instructions: PathBuf,
    },
    NotFound,
    Conflict,
    ReservedName,
    Invalid {
        diagnostics: Vec<String>,
    },
}

fn skill_catalog(
    In(params): Request<SkillCatalogParams>,
    host: Res<AgentHost>,
) -> Result<SkillCatalogView, BrpError> {
    let params = params?;
    let catalog = host.skill_catalog().map_err(BrpError::internal)?;
    let lookup = params.name.as_deref().map(|name| {
        if SkillCatalog::is_builtin(name) {
            SkillLookupView::BuiltIn
        } else {
            match catalog.resolve(name) {
                Ok(skill) => SkillLookupView::Available {
                    directory: skill.directory.to_owned(),
                    instructions: skill.instructions_path(),
                },
                Err(SkillLookupError::NotFound) => SkillLookupView::NotFound,
                Err(SkillLookupError::Conflict) => SkillLookupView::Conflict,
                Err(SkillLookupError::ReservedName) => SkillLookupView::ReservedName,
                Err(SkillLookupError::Invalid(diagnostics)) => SkillLookupView::Invalid {
                    diagnostics: diagnostics.iter().map(ToString::to_string).collect(),
                },
            }
        }
    });
    Ok(SkillCatalogView {
        entries: catalog
            .entries()
            .iter()
            .map(|entry| SkillEntryView {
                directory: entry.directory.clone(),
                name: entry.name.clone(),
                display_name: entry.display_name().into_owned(),
                description: entry.description.clone(),
                diagnostics: entry.diagnostics.iter().map(ToString::to_string).collect(),
            })
            .collect(),
        available_names: catalog.complete(""),
        automatic_names: catalog
            .available_for_matching()
            .map(|skill| skill.name.to_owned())
            .collect(),
        lookup,
    })
}

#[derive(Deserialize, JsonSchema)]
struct SkillReferencesParams {
    text: String,
}

#[derive(Serialize, JsonSchema)]
struct SelectedSkillView {
    name: String,
    instructions: String,
    source: Option<PathBuf>,
}

fn resolve_skill_references(
    In(params): Request<SkillReferencesParams>,
    host: Res<AgentHost>,
) -> Result<Vec<SelectedSkillView>, BrpError> {
    let params = params?;
    Ok(host
        .running_connection()
        .map_err(BrpError::internal)?
        .resolve_skill_references(&params.text)
        .map_err(BrpError::internal)?
        .into_iter()
        .map(|skill| SelectedSkillView {
            name: skill.name,
            instructions: skill.instructions,
            source: skill.source,
        })
        .collect())
}

fn mcp_catalog(In(params): Request, host: Res<AgentHost>) -> Result<McpCatalog, BrpError> {
    params?;
    host.mcp_catalog()
        .map(|catalog| (*catalog).clone())
        .map_err(BrpError::internal)
}

fn agent_state(In(params): Request, host: Res<AgentHost>) -> Result<&'static str, BrpError> {
    params?;
    Ok(host.brp_lifecycle())
}

#[derive(Serialize, JsonSchema)]
pub struct SelectionView {
    model: String,
    effort: String,
    fast: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SelectionChange {
    Model(String),
    Effort(String),
    Fast(bool),
}

impl SelectionChange {
    pub fn edit(&self) -> crate::ModelEdit<'_> {
        match self {
            Self::Model(id) => crate::ModelEdit::Model(id),
            Self::Effort(effort) => crate::ModelEdit::Effort(effort),
            Self::Fast(value) => crate::ModelEdit::Fast(*value),
        }
    }
}

impl From<&crate::ModelSelection> for SelectionView {
    fn from(selection: &crate::ModelSelection) -> Self {
        Self {
            model: selection.model.clone(),
            effort: selection.effort.clone(),
            fast: selection.fast,
        }
    }
}

fn model_defaults(
    In(params): Request,
    defaults: Res<crate::ModelDefaults>,
) -> Result<Option<SelectionView>, BrpError> {
    params?;
    Ok(defaults.0.as_ref().map(SelectionView::from))
}

#[derive(Serialize, JsonSchema)]
#[serde(tag = "state", rename_all = "snake_case")]
enum CatalogView {
    WaitingForAccount,
    Loading,
    Ready { models: Vec<ModelView> },
    Failed { reason: String },
}

#[derive(Serialize, JsonSchema)]
struct ModelView {
    id: String,
    efforts: Vec<String>,
    fast: bool,
}

fn model_directory(
    In(params): Request,
    directory: Res<crate::ModelDirectory>,
) -> Result<CatalogView, BrpError> {
    params?;
    Ok(match &*directory {
        crate::ModelDirectory::WaitingForAccount => CatalogView::WaitingForAccount,
        crate::ModelDirectory::Loading => CatalogView::Loading,
        crate::ModelDirectory::Ready(models) => CatalogView::Ready {
            models: models
                .iter()
                .map(|model| ModelView {
                    id: model.id.clone(),
                    efforts: model.efforts.clone(),
                    fast: model.fast,
                })
                .collect(),
        },
        crate::ModelDirectory::Failed(reason) => CatalogView::Failed {
            reason: reason.clone(),
        },
    })
}

fn close_app(
    In(params): Request,
    host: Res<AgentHost>,
    mut requests: MessageWriter<AppShutdownRequested>,
) -> Result<bool, BrpError> {
    params?;
    if host.is_closing() {
        return Ok(false);
    }
    requests.write(AppShutdownRequested::Brp);
    Ok(true)
}

#[derive(Serialize, JsonSchema)]
struct ApiConfigStatus {
    login_directory: Option<PathBuf>,
}

fn api_config(In(params): Request, host: Res<AgentHost>) -> Result<ApiConfigStatus, BrpError> {
    params?;
    let connection = host.running_connection().map_err(BrpError::internal)?;
    Ok(ApiConfigStatus {
        login_directory: connection.api_directory(),
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ImageEditParams {
    #[schemars(with = "String")]
    session: agentelier_bridge_connection::SessionId,
    source: ImageSourceParams,
    prompt: String,
    #[serde(default)]
    operation: agentelier_bridge_connection::ImageEditOperation,
}

#[derive(Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ImageSourceParams {
    Artifact { id: String },
    Attachment { key: String },
}

fn image_edit_submit(
    In(params): Request<ImageEditParams>,
    world: &mut World,
) -> Result<String, BrpError> {
    let params = params?;
    use agentelier_bridge_connection::{ImageEditRequest, SessionImage, SessionImageSource};
    let source = match params.source {
        ImageSourceParams::Artifact { id } => SessionImageSource::Artifact {
            id: id
                .parse()
                .map_err(agentelier_ui_runtime::brp::invalid_params)?,
        },
        ImageSourceParams::Attachment { key } => SessionImageSource::Attachment { key },
    };
    AgentHost::submit_image_edit(
        world,
        ImageEditRequest {
            source: SessionImage {
                session: params.session,
                source,
            },
            prompt: params.prompt,
            operation: params.operation,
        },
    )
    .map(|id| id.to_string())
    .map_err(BrpError::internal)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ImageEditStatusParams {
    #[schemars(with = "String")]
    request_id: agentelier_bridge_connection::MessageId,
}

#[derive(Serialize, JsonSchema)]
#[serde(tag = "status", rename_all = "snake_case")]
enum ImageEditStatusView {
    Pending,
    Running,
    Succeeded { artifact: String },
    Failed { reason: String },
}

fn image_edit_status(
    In(params): Request<ImageEditStatusParams>,
    host: Res<AgentHost>,
) -> Result<Option<ImageEditStatusView>, BrpError> {
    use agentelier_bridge_connection::ImageEditStatus as Status;
    Ok(host
        .image_edit_status(params?.request_id)
        .map(|status| match status {
            Status::Pending => ImageEditStatusView::Pending,
            Status::Running => ImageEditStatusView::Running,
            Status::Succeeded { artifact } => ImageEditStatusView::Succeeded {
                artifact: artifact.to_string(),
            },
            Status::Failed { reason } => ImageEditStatusView::Failed { reason },
        }))
}
