use agentelier_agent_models::{
    AssistantMessage, AssistantPhase, ChatChannel, ModelSelection, ResponseUsage,
};
use agentelier_agent_projects::{
    InstructionLoadError, ProjectId, ProjectInstructions, ProjectStore,
};
use agentelier_agent_records::{now, read_record, temporary_record};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::{
    collections::{HashMap, HashSet, hash_map::Entry as HashEntry},
    fmt, fs, io,
    os::windows::fs::OpenOptionsExt,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, OnceLock},
};
pub use uuid::Uuid as SessionId;

mod artifacts;
mod attachments;
mod audio;
pub use audio::UserAudio;
mod checkpoint;
mod citations;
mod collaboration;
mod journal;
mod payload;
pub use journal::memory::{SavedExchange, SavedTurn, SavedTurnRange};
pub use payload::StoredText;
mod removal;
mod reply_artifacts;
mod sliders;
mod summary;
mod tools;
pub use artifacts::{
    Artifact, ArtifactId, ArtifactMedia, AudioFormat, ImageFormat, SessionImage, SessionImageSource,
};
pub use attachments::AttachmentCopy;
pub use checkpoint::{ContextEvent, ContextSource};
pub use citations::WebCitation;
pub use collaboration::{
    CollaborationContent, CollaborationInput, Collaborator, DelegatedTask, DelegationKind,
    DelegationStatus,
};
use journal::Entry;
pub use reply_artifacts::{
    ArtifactColor, CANVAS_2D_SIZE, Canvas2dDrawing, ProjectedCanvasGeometry, ProjectedCanvasItem,
    ReplyArtifactDrawing, ReplyArtifactDrawings, ReplyArtifactOutput,
};
pub use reply_artifacts::{
    Canvas3dDrawing, Canvas3dView, ProjectedSpatialGeometry, ProjectedSpatialItem,
};
pub use reply_artifacts::{
    PreparedReplyArtifact, PreparedReplyArtifactNode, ReplyArtifact, ReplyArtifactCondition,
    ReplyArtifactDefinition, ReplyArtifactEvent, ReplyArtifactInteraction, ReplyArtifactNode,
    ReplyArtifactOption, ReplyArtifactParameter, ReplyArtifactScript, ReplyArtifactSkillScript,
    ReplyArtifactState, ReplyArtifactValue, ReplyArtifactValues, ReplyArtifactVersion,
    ReplyButtonCommand, ReplyButtonRole, ReplyPlaybackSpec,
};
pub use reply_artifacts::{
    PreparedReplyArtifactRevision, ReplyArtifactRevision, ReplyArtifactUpdate,
};
pub use sliders::{LoadedSlider, SliderArtifact, SliderDefinition, SliderVersion};
pub use sliders::{SliderRevision, SliderUpdate};
pub use summary::SessionSummary;
pub use tools::{
    ExecutionId, ProcessExit, RequestDelivery, ResultPersistence, TaskExecution, TaskId,
    TaskOrigin, TaskResources, ToolAttachment, ToolCompletion, ToolHistoryPosition, ToolOutput,
    ToolResult, ToolTask,
};

const BASE_FILE: &str = "session.json";
const FILE_SHARE_READ: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Session {
    pub id: SessionId,
    pub project_id: Option<ProjectId>,
    pub directory: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    project_instructions: Option<Arc<ProjectInstructions>>,
    #[serde(skip)]
    project_instructions_after_turns: usize,
    pub name: Option<SessionName>,
    #[serde(default)]
    pub archived: bool,
    pub channel: ChatChannel,
    pub selection: ModelSelection,
    pub turns: Vec<Arc<Turn>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<u64>,
    pub updated_at: u64,
    #[serde(skip)]
    log_bytes: u64,
    #[serde(skip)]
    send_restriction: Option<SendRestriction>,
    #[serde(skip)]
    tool_tasks: Arc<std::collections::BTreeMap<TaskId, ToolTask>>,
    #[serde(skip)]
    tool_outputs: Arc<Vec<ToolOutput>>,
    #[serde(skip)]
    artifacts: Arc<HashMap<ArtifactId, Artifact>>,
    #[serde(skip)]
    reply_artifacts: Arc<HashMap<ArtifactId, ReplyArtifact>>,
    #[serde(skip)]
    sliders: Arc<HashMap<ArtifactId, SliderArtifact>>,
    #[serde(skip)]
    delegations: Arc<Vec<DelegatedTask>>,
    #[serde(skip)]
    inbox: Arc<Vec<collaboration::InboxEntry>>,
}

#[derive(Debug)]
pub enum SessionPrepareError {
    UnsupportedEffort(String),
    Directory { path: PathBuf, reason: io::Error },
    Instructions(InstructionLoadError),
}

impl fmt::Display for SessionPrepareError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedEffort(effort) => write!(f, "API 渠道不支持 {effort} 推理强度"),
            Self::Directory { path, reason } => write!(
                f,
                "工作目录不可用，请重新选择或清除（{}）：{reason}",
                path.display()
            ),
            Self::Instructions(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for SessionPrepareError {}

impl Session {
    pub fn prepare(
        project_id: Option<ProjectId>,
        directory: Option<PathBuf>,
        channel: ChatChannel,
        selection: ModelSelection,
    ) -> Result<Self, SessionPrepareError> {
        if !channel.supports(&selection) {
            return Err(SessionPrepareError::UnsupportedEffort(selection.effort));
        }
        if let Some(path) = &directory {
            ProjectStore::check_directory(path).map_err(|reason| {
                SessionPrepareError::Directory {
                    path: path.clone(),
                    reason,
                }
            })?;
        }
        let project_instructions = ProjectInstructions::load(directory.as_deref())
            .map_err(SessionPrepareError::Instructions)?;
        let created_at = now();
        Ok(Self {
            id: SessionId::new_v4(),
            project_id,
            directory,
            project_instructions: Some(Arc::new(project_instructions)),
            project_instructions_after_turns: 0,
            channel,
            selection,
            name: Some(SessionName::temporary("新聊天")),
            archived: false,
            turns: Vec::new(),
            created_at: Some(created_at),
            updated_at: created_at,
            log_bytes: 0,
            send_restriction: None,
            tool_tasks: Arc::default(),
            tool_outputs: Arc::default(),
            artifacts: Arc::default(),
            reply_artifacts: Arc::default(),
            sliders: Arc::default(),
            delegations: Arc::default(),
            inbox: Arc::default(),
        })
    }

    pub fn project_instructions(&self) -> Option<&ProjectInstructions> {
        self.project_instructions.as_deref()
    }

    pub fn project_instructions_after_turns(&self) -> usize {
        self.project_instructions_after_turns
    }

    pub fn is_at_least_as_recent_as(&self, other: &Self) -> bool {
        self.log_bytes >= other.log_bytes
    }

    pub fn send_restriction(&self) -> Option<SendRestriction> {
        self.send_restriction
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SendRestriction {
    ContextAtCapacity,
    UnsupportedEffort,
}

impl SendRestriction {
    pub fn message(self) -> &'static str {
        match self {
            Self::ContextAtCapacity => "压缩后的上下文仍达到限制，请新建会话继续。",
            Self::UnsupportedEffort => "当前渠道不再支持此推理档位，请新建会话继续。",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionName {
    pub text: String,
    pub source: NameSource,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum NameSource {
    Temporary,
    Manual,
    Model,
}

impl SessionName {
    fn temporary(user: &str) -> Self {
        const TITLE_CHARACTERS: usize = 40;
        Self {
            text: user
                .trim()
                .chars()
                .take(TITLE_CHARACTERS)
                .map(|c| if c.is_whitespace() { ' ' } else { c })
                .collect(),
            source: NameSource::Temporary,
        }
    }
}

pub type TurnId = uuid::Uuid;
pub type MessageId = uuid::Uuid;
pub type DocumentId = uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Turn {
    pub id: TurnId,
    pub messages: Vec<HistoryMessage>,
    pub status: ReplyStatus,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "role", rename_all = "snake_case")]
pub enum HistoryMessage {
    User(UserMessage),
    Assistant(Reply),
    Collaboration(CollaborationInput),
}

impl HistoryMessage {
    pub fn id(&self) -> MessageId {
        match self {
            Self::User(message) => message.id,
            Self::Assistant(reply) => reply.id,
            Self::Collaboration(input) => input.id,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserMessage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub microphone_wav: Option<Arc<str>>,
    pub id: MessageId,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub screenshots: Vec<UserScreenshot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub documents: Vec<UserDocument>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audios: Vec<UserAudio>,
}

impl UserMessage {
    fn title_text(&self) -> &str {
        if !self.text.trim().is_empty() {
            &self.text
        } else if let Some(document) = self.documents.first() {
            &document.filename
        } else if let Some(audio) = self.audios.first() {
            &audio.filename
        } else if let Some(image) = self.screenshots.first() {
            image.filename.as_deref().unwrap_or("截图")
        } else {
            &self.text
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserDocument {
    pub id: DocumentId,
    pub filename: String,
    pub data_url: Arc<str>,
}

impl UserDocument {
    pub fn size(&self) -> usize {
        agentelier_agent_models::file_input::decoded_bytes(&self.data_url)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StickerPlacement {
    Block,
    Inline { byte: usize },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserScreenshot {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sticker: Option<StickerPlacement>,
    pub id: uuid::Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
    pub width: u32,
    pub height: u32,
    pub png_base64: StoredText,
}

impl UserScreenshot {
    pub fn sticker_label(index: usize) -> String {
        format!("[表情图{}]", index + 1)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reply {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix_layout: Option<Arc<agentelier_agent_models::PrefixLayout>>,
    pub id: MessageId,
    pub text: String,
    pub result: ResponseResult,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    messages: Vec<AssistantMessage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    usage: Option<ResponseUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    task_instruction_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    recalled_memory_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    memory_context_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tool_declaration_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    completed_before_stop: Vec<serde_json::Value>,
}

impl Reply {
    pub fn new(
        id: MessageId,
        text: String,
        messages: Vec<AssistantMessage>,
        result: ResponseResult,
        usage: Option<ResponseUsage>,
    ) -> Self {
        Self {
            prefix_layout: None,
            id,
            text,
            messages,
            result,
            usage,
            task_instruction_tokens: None,
            recalled_memory_tokens: None,
            memory_context_tokens: None,
            tool_declaration_tokens: None,
            completed_before_stop: Vec::new(),
        }
    }

    pub fn stopped(
        id: MessageId,
        text: String,
        messages: Vec<AssistantMessage>,
        items: impl Iterator<Item = (usize, serde_json::Value)>,
    ) -> Self {
        let mut reply = Self::new(id, text, messages, ResponseResult::Stopped, None);
        reply.retain_stopped_output(items);
        reply
    }

    fn retain_stopped_output(&mut self, items: impl Iterator<Item = (usize, serde_json::Value)>) {
        // A stopped response can contain many individually completed reasoning items.
        for (index, item) in items {
            if matches!(item["type"].as_str(), Some("reasoning" | "function_call"))
                || item["status"]
                    .as_str()
                    .is_some_and(|status| status != "completed")
            {
                continue;
            }
            // Citations refer to positions in the retained output.
            if item["type"] == "message"
                && let Some(message) = self
                    .messages
                    .iter_mut()
                    .find(|m| m.output_index == Some(index))
            {
                message.output_index = Some(self.completed_before_stop.len());
            }
            self.completed_before_stop.push(item);
        }
    }

    pub fn messages(&self) -> Cow<'_, [AssistantMessage]> {
        if !self.messages.is_empty() || self.text.is_empty() {
            return Cow::Borrowed(&self.messages);
        }
        let mut restored: Vec<_> = self
            .context_items()
            .iter()
            .enumerate()
            .filter_map(|(index, item)| AssistantMessage::from_output(index, item))
            .filter(|message| !message.text.is_empty())
            .collect();
        if matches!(self.result, ResponseResult::Completed(_)) && !restored.is_empty() {
            return Cow::Owned(restored);
        }
        let mut remaining = self.text.as_str();
        for message in &restored {
            let Some(tail) = remaining.strip_prefix(&message.text) else {
                restored.clear();
                remaining = &self.text;
                break;
            };
            remaining = tail;
        }
        if !remaining.is_empty() {
            restored.push(AssistantMessage {
                output_index: None,
                phase: None,
                text: remaining.to_owned(),
            });
        }
        Cow::Owned(restored)
    }

    pub fn context_items(&self) -> &[serde_json::Value] {
        match &self.result {
            ResponseResult::Completed(items) => items,
            ResponseResult::Stopped | ResponseResult::Failed(_) => &self.completed_before_stop,
        }
    }

    pub fn record_interrupted_opening(&mut self, spoken: String) {
        // The stream ended before a complete tool call could own the playback receipt.
        let items = match &mut self.result {
            ResponseResult::Completed(items) => items,
            ResponseResult::Stopped | ResponseResult::Failed(_) => &mut self.completed_before_stop,
        };
        items.push(serde_json::json!({
            "type":"message", "role":"assistant", "phase":"commentary",
            "content":[{"type":"output_text", "text":spoken, "annotations":[]}]
        }));
        if !self.text.is_empty() {
            self.text.push('\n');
        }
        self.text.push_str(&spoken);
        self.messages.push(AssistantMessage {
            output_index: None,
            phase: Some(AssistantPhase::Commentary),
            text: spoken,
        });
    }

    pub fn withhold_final_speech(&mut self) {
        if let ResponseResult::Completed(items) = &mut self.result {
            items.retain(|item| item["type"] != "function_call");
        }
    }

    pub fn withhold_final_text(&mut self) {
        self.messages
            .retain(|message| message.phase == Some(AssistantPhase::Commentary));
        self.text = self
            .messages
            .iter()
            .filter(|message| !message.text.is_empty())
            .map(|message| message.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let items = match &mut self.result {
            ResponseResult::Completed(items) => items,
            ResponseResult::Stopped => &mut self.completed_before_stop,
            ResponseResult::Failed(_) => return,
        };
        items.retain(|item| {
            item["type"] != "message"
                || item["role"] != "assistant"
                || item["phase"] == "commentary"
        });
    }

    pub fn stop_at_boundary(&mut self) {
        if let ResponseResult::Completed(items) =
            std::mem::replace(&mut self.result, ResponseResult::Stopped)
        {
            self.retain_stopped_output(items.into_iter().enumerate());
        }
        self.usage = None;
        self.task_instruction_tokens = None;
        self.recalled_memory_tokens = None;
        self.memory_context_tokens = None;
        self.tool_declaration_tokens = None;
    }

    pub fn usage(&self) -> Option<ResponseUsage> {
        self.usage
    }

    pub fn set_task_instruction_tokens(&mut self, tokens: u64) {
        self.task_instruction_tokens = (tokens != 0).then_some(tokens);
    }

    pub fn task_instruction_tokens(&self) -> u64 {
        self.task_instruction_tokens.unwrap_or(0)
    }

    pub fn set_tool_declaration_tokens(&mut self, tokens: u64) {
        self.tool_declaration_tokens = Some(tokens);
    }

    pub fn tool_declaration_tokens(&self) -> Option<u64> {
        self.tool_declaration_tokens
    }

    pub fn set_memory_context_tokens(&mut self, tokens: u64) {
        self.memory_context_tokens = Some(tokens);
    }

    pub fn memory_context_tokens(&self) -> Option<u64> {
        self.memory_context_tokens
    }

    pub fn recalled_memory_tokens(&self) -> u64 {
        self.recalled_memory_tokens.unwrap_or(0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResponseResult {
    Completed(Vec<serde_json::Value>),
    Stopped,
    Failed(String),
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub enum ReplyStatus {
    Pending,
    Completed,
    Failed(String),
    Stopped,
    Interrupted,
}

impl Turn {
    fn start(id: TurnId) -> Self {
        Self {
            id,
            messages: Vec::new(),
            status: ReplyStatus::Pending,
        }
    }

    pub fn first_user(&self) -> Option<&UserMessage> {
        self.messages.iter().find_map(|entry| match entry {
            HistoryMessage::User(user) => Some(user),
            _ => None,
        })
    }

    pub fn last_reply(&self) -> Option<&Reply> {
        self.messages.iter().rev().find_map(|entry| match entry {
            HistoryMessage::Assistant(reply) => Some(reply),
            _ => None,
        })
    }
}

pub struct SessionStore {
    directory: PathBuf,
    operations: Mutex<HashSet<SessionId>>,
    reply_artifact_skill_lookup: OnceLock<Box<ReplyArtifactSkillLookup>>,
    on_archive: OnceLock<Box<dyn Fn(SessionId) + Send + Sync>>,
}

type ReplyArtifactSkillLookup =
    dyn Fn(&ReplyArtifactSkillScript) -> io::Result<Option<String>> + Send + Sync;

pub struct SessionListing {
    pub entries: Vec<SessionSummary>,
    pub errors: Vec<String>,
}

impl SessionStore {
    pub fn new(directory: PathBuf) -> Self {
        Self {
            directory,
            operations: Mutex::default(),
            reply_artifact_skill_lookup: OnceLock::new(),
            on_archive: OnceLock::new(),
        }
    }

    pub fn load(&self, id: SessionId) -> io::Result<Session> {
        let mut opened = self.lock();
        let mut session = self.load_unlocked(id)?;
        if !opened.contains(&id) {
            self.recover_tool_calls(&mut session)?;
            opened.insert(id);
        }
        Ok(session)
    }

    pub fn chat_location(&self, id: SessionId) -> io::Result<(Option<PathBuf>, Option<ProjectId>)> {
        let _guard = self.lock();
        let session = self.read_base(id)?;
        Ok((session.directory, session.project_id))
    }

    pub fn context_metadata(
        &self,
        id: SessionId,
    ) -> io::Result<Option<(String, Option<SendRestriction>)>> {
        let _guard = self.lock();
        let session = match self.read_base(id) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            result => result?,
        };
        let restriction = self.read_send_restriction(&session)?;
        Ok(Some((session.selection.model, restriction)))
    }

    fn lock(&self) -> MutexGuard<'_, HashSet<SessionId>> {
        let started = std::time::Instant::now();
        let guard = self
            .operations
            .lock()
            .unwrap_or_else(|_| panic!("Session store lock was poisoned"));
        let wait = started.elapsed();
        if wait.as_millis() > 0 {
            tracing::debug!(wait_us = wait.as_micros(), "已等待会话存储锁");
        }
        guard
    }

    fn load_history(&self, id: SessionId) -> io::Result<Session> {
        removal::recover(self, id)?;
        let mut session = self.read_base(id)?;
        self.replay_log(&mut session)?;
        Ok(session)
    }

    fn load_unlocked(&self, id: SessionId) -> io::Result<Session> {
        let mut session = self.load_history(id)?;
        session.artifacts = Arc::new(self.artifacts(id)?);
        session.send_restriction = self.read_send_restriction(&session)?;
        Ok(session)
    }

    fn read_base(&self, id: SessionId) -> io::Result<Session> {
        let session: Session = read_record(&self.base_path(id))?;
        if session.id != id {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("无效的会话记录 {id}"),
            ));
        }
        Ok(session)
    }

    fn session_dir(&self, id: SessionId) -> PathBuf {
        self.directory.join(id.to_string())
    }

    fn base_path(&self, id: SessionId) -> PathBuf {
        self.session_dir(id).join(BASE_FILE)
    }

    fn base_for_write(&self, id: SessionId) -> io::Result<fs::File> {
        fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(self.base_path(id))
    }

    pub fn summaries(&self) -> io::Result<SessionListing> {
        let _guard = self.lock();
        let mut failures = removal::recover_all(self)?;
        let mut entries = Vec::new();
        let directories = match fs::read_dir(&self.directory) {
            Err(reason) if reason.kind() == io::ErrorKind::NotFound => {
                return Ok(SessionListing {
                    entries,
                    errors: Vec::new(),
                });
            }
            result => result?,
        };
        for directory in directories {
            let directory = directory?;
            if directory.file_type()?.is_dir()
                && let Some(id) = directory
                    .file_name()
                    .to_str()
                    .and_then(|name| name.parse().ok())
                && let HashEntry::Vacant(slot) = failures.entry(id)
            {
                match self.read_summary(id) {
                    Ok(summary) => entries.push(summary),
                    Err(reason) => {
                        slot.insert(reason);
                    }
                }
            }
        }
        entries.sort_unstable_by_key(SessionSummary::newest_first);
        let errors = failures
            .into_iter()
            .map(|(id, reason)| format!("{id}：{reason}"))
            .collect();
        Ok(SessionListing { entries, errors })
    }

    pub fn delete(&self, id: SessionId) -> io::Result<()> {
        let mut opened = self.lock();
        self.check_delete_unlocked(id, &mut opened)?;
        removal::delete(self, id)?;
        opened.remove(&id);
        Ok(())
    }

    pub fn check_delete(&self, id: SessionId) -> io::Result<()> {
        self.check_delete_unlocked(id, &mut self.lock())
    }

    pub fn finish_shutdown(&self) -> io::Result<()> {
        let opened = self.lock();
        for &id in opened.iter() {
            let mut session = self.load_unlocked(id)?;
            self.recover_tool_calls(&mut session)?;
            if session
                .turns
                .iter()
                .any(|turn| turn.status == ReplyStatus::Pending)
                || session.tool_tasks().values().any(|task| {
                    task.output_id.is_none() || task.resources == TaskResources::ReleaseUnconfirmed
                })
            {
                return Err(io::Error::other(format!(
                    "会话 {id} 仍有待确认的收尾记录。"
                )));
            }
        }
        Ok(())
    }

    fn check_delete_unlocked(
        &self,
        id: SessionId,
        opened: &mut HashSet<SessionId>,
    ) -> io::Result<()> {
        let mut session = self.load_unlocked(id)?;
        if !opened.contains(&id) {
            self.recover_tool_calls(&mut session)?;
            self.interrupt_unlocked(&mut session, None);
            opened.insert(id);
        }
        if session
            .turns
            .iter()
            .any(|turn| turn.status == ReplyStatus::Pending)
            || session.tool_tasks().values().any(|task| {
                task.result.is_none()
                    || task.output_id.is_none()
                    || task.persistence != ResultPersistence::Committed
                    || task.resources == TaskResources::ReleaseUnconfirmed
            })
        {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "会话仍有待收尾或待提交的工作。",
            ));
        }
        Ok(())
    }

    pub fn contains(&self, id: SessionId) -> io::Result<bool> {
        let _guard = self.lock();
        self.base_path(id).try_exists()
    }

    pub fn create_session(&self, session: &Session) {
        let mut opened = self.lock();
        expect_execution(session.id, "session_created", self.create_unlocked(session));
        opened.insert(session.id);
    }

    pub fn initialize_project_instructions(
        &self,
        id: SessionId,
    ) -> Result<Session, InstructionLoadError> {
        let _guard = self.lock();
        let mut session = expect_execution(id, "project_instructions", self.load_unlocked(id));
        if session.project_instructions.is_none() {
            let instructions = ProjectInstructions::load(session.directory.as_deref())?;
            self.append_execution(
                &mut session,
                Entry::ProjectInstructionsInitialized {
                    instructions: Arc::new(instructions),
                },
            );
        }
        Ok(session)
    }

    fn create_unlocked(&self, session: &Session) -> io::Result<()> {
        fs::create_dir_all(&self.directory)?;
        let pending = tempfile::tempdir_in(&self.directory)?;
        temporary_record(pending.path(), session)?
            .persist_noclobber(pending.path().join(BASE_FILE))
            .map_err(|error| error.error)?;
        fs::rename(pending.path(), self.session_dir(session.id))
    }

    pub fn start_turn(&self, session: &mut Session) -> TurnId {
        let _guard = self.lock();
        self.interrupt_unlocked(session, None);
        let turn = TurnId::new_v4();
        self.append_execution(session, Entry::TurnStarted { turn });
        turn
    }

    pub fn accept_users(&self, session: &mut Session, turn: TurnId, users: Vec<UserMessage>) {
        let _guard = self.lock();
        for message in users {
            self.append_execution(
                session,
                Entry::UserAccepted {
                    turn,
                    message,
                    updated_at: now(),
                },
            );
        }
    }

    pub fn record_response(&self, session: &mut Session, turn: TurnId, reply: Reply) {
        self.record_response_with_tools(session, turn, reply, Vec::new());
    }

    pub fn record_response_with_tools(
        &self,
        session: &mut Session,
        turn: TurnId,
        reply: Reply,
        tasks: Vec<ToolTask>,
    ) {
        let _guard = self.lock();
        self.append_execution(session, Entry::ResponseRecorded { turn, reply, tasks });
    }

    pub fn end_turn(&self, session: &mut Session, turn: TurnId, status: ReplyStatus) {
        let _guard = self.lock();
        self.append_execution(
            session,
            Entry::TurnEnded {
                turn,
                status,
                ended_at: Some(now()),
            },
        );
    }

    pub fn interrupt_pending(&self, session: &mut Session, active_turn: Option<TurnId>) {
        let _guard = self.lock();
        self.interrupt_unlocked(session, active_turn);
    }

    fn interrupt_unlocked(&self, session: &mut Session, active_turn: Option<TurnId>) {
        for index in 0..session.turns.len() {
            let turn = &session.turns[index];
            if Some(turn.id) != active_turn && turn.status == ReplyStatus::Pending {
                self.append_execution(
                    session,
                    Entry::TurnEnded {
                        turn: turn.id,
                        status: ReplyStatus::Interrupted,
                        ended_at: Some(now()),
                    },
                );
            }
        }
    }

    fn append_execution(&self, session: &mut Session, entry: Entry) {
        let event = entry.execution_name();
        expect_execution(session.id, event, self.commit_entry(session, entry));
    }

    pub fn rename(&self, id: SessionId, name: &str) -> io::Result<Session> {
        if name.trim().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "会话名称不能为空",
            ));
        }
        let _guard = self.lock();
        let mut session = self.load_unlocked(id)?;
        self.commit_entry(
            &mut session,
            Entry::Name {
                name: SessionName {
                    text: name.to_owned(),
                    source: NameSource::Manual,
                },
            },
        )?;
        Ok(session)
    }

    pub fn apply_model_name(&self, id: SessionId, candidate: &str) -> io::Result<Option<Session>> {
        let _guard = self.lock();
        let mut session = match self.load_unlocked(id) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            result => result?,
        };
        if session
            .name
            .as_ref()
            .is_some_and(|name| name.source != NameSource::Temporary)
        {
            return Ok(None);
        }
        self.commit_entry(
            &mut session,
            Entry::Name {
                name: SessionName {
                    text: candidate.to_owned(),
                    source: NameSource::Model,
                },
            },
        )?;
        Ok(Some(session))
    }

    pub fn register_archive_listener(&self, listener: impl Fn(SessionId) + Send + Sync + 'static) {
        assert!(
            self.on_archive.set(Box::new(listener)).is_ok(),
            "Session archive listener registered twice"
        );
    }

    pub fn is_archived(&self, id: SessionId) -> io::Result<bool> {
        let _guard = self.lock();
        Ok(self.read_summary(id)?.archived)
    }

    pub fn set_archived(&self, id: SessionId, archived: bool) -> io::Result<Session> {
        let _guard = self.lock();
        let mut session = self.load_unlocked(id)?;
        self.commit_entry(&mut session, Entry::Archive { archived })?;
        if archived && let Some(notify) = self.on_archive.get() {
            notify(id);
        }
        Ok(session)
    }
}

pub fn expect_execution<T>(session: SessionId, event: &str, result: io::Result<T>) -> T {
    result.unwrap_or_else(|error| {
        tracing::error!(%session, event, %error, "会话执行存储操作失败");
        panic!("Session {session} storage operation {event} failed: {error}");
    })
}
