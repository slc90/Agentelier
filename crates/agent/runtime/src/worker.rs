use crate::image_edits::ImageEdits;
pub use crate::image_edits::{
    DEFAULT_ERASE_WIDTH, ImageComment, ImageEditOperation, ImageEditRequest, ImageEditStatus,
    ImagePoint, ImageRatio, ImageStroke, MAX_ERASE_WIDTH, MAX_IMAGE_COMMENTS, MIN_ERASE_WIDTH,
    MarkupColor, paint_comments, paint_erase_preview, paint_markup,
};
use crate::{
    ChatFileQuery, ChatFileScope, ChatFileUpdate, McpCatalog, MemoryEdit, MemoryJobState,
    MemoryScanRange, MemoryScheduleStatus, MemoryWiki, SelectedSkill, SkillCatalog,
    SkillReferenceError,
    chat_files::{self, FileCatalogs, FileQueryListener, FileReference, FileReferenceError},
    expression::{ExpressionJob, ExpressionRequests},
    mcp::McpServers,
    memory::Memory,
    memory::{
        consolidation,
        jobs::MemoryJobs,
        observation,
        schedule::{self, MemorySchedule},
    },
    reference_text::ReferenceText,
    skills::{library::SkillLibrary, references},
    tools::ToolRuntime,
    voice::{Service, Voice},
};
use agentelier_agent_account::{
    AccessCredential, AccessError, AccountHandle, AccountState, LoginError,
};
use agentelier_agent_codex_client::CodexClient;
use agentelier_agent_projects::ProjectStore;
use agentelier_agent_session_store::{
    MessageId, SendRestriction, SessionId, SessionStore, UserMessage,
};
use agentelier_agent_turns::{EnqueueError, QueuedUser, SessionManager, SkillSuggestion};
use std::{
    collections::{HashMap, hash_map::Entry},
    fmt, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    thread::{self, JoinHandle},
};
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinSet,
};
use tokio_util::sync::CancellationToken;
use tracing::debug;

pub use crate::tools::ToolActivity;
pub use crate::tools::world::{WorldOperation, WorldReply, WorldRequest};
pub use agentelier_agent_codex_client::{CodexUsage, CodexUsageWindow};
pub use agentelier_agent_turns::{
    ChatEvent, ContextPhase, ContextStatus, ReplyUpdate, RequestCompaction, SessionTarget,
};

#[cfg(feature = "brp")]
#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DoodlePreview {
    pub(crate) shape: agentelier_agent_desktop::doodle::Shape,
    pub(crate) color: Option<agentelier_agent_desktop::doodle::Ink>,
    pub(crate) ms: Option<u32>,
}

pub enum WorkerCommand {
    SubmitChat(SessionTarget),
    WarmExpressionConnection,
    SelectExpression(ExpressionJob),
    QueryChatFiles {
        operation_id: u64,
        scope: ChatFileScope,
        cancellation: CancellationToken,
    },
    ExtractMemory {
        started_at: u64,
    },
    ConsolidateMemory {
        started_at: u64,
    },
    NameSession {
        session_id: SessionId,
        operation_id: u64,
        channel: agentelier_agent_models::ChatChannel,
        model: String,
        first_message: String,
    },
    LoadModels,
    LoadCodexUsage {
        operation_id: u64,
    },
    Restore(Option<PathBuf>),
    Login {
        operation_id: u64,
        directory: PathBuf,
    },
    AccessCredential(oneshot::Sender<Result<AccessCredential, WorkerAccessError>>),
}

pub enum WorkerEvent {
    CodexUpdateAvailable,
    VoiceFailed(String),
    Chat(ChatEvent),
    ChatFilesUpdated {
        operation_id: u64,
        update: ChatFileUpdate,
    },
    WorldRequested(WorldRequest),
    ImageEditUpdated,
    SessionNamed {
        session_id: SessionId,
        operation_id: u64,
        result: Result<String, String>,
    },
    ModelsLoaded(Result<Vec<agentelier_agent_models::Model>, String>),
    CodexUsageLoaded {
        operation_id: u64,
        result: Result<CodexUsage, String>,
    },
    Restored(AccountState),
    AuthorizationLink {
        operation_id: u64,
        url: String,
    },
    LoginFinished {
        operation_id: u64,
        result: Result<(), LoginError>,
    },
    AccountChanged(AccountState),
    McpCatalogChanged,
    MemoryPublished,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerAccessError {
    Closed,
    Access(AccessError),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubmitError {
    Closed,
    DuplicateOperation,
    SessionRestricted(SendRestriction),
    SessionStopping,
    #[cfg(feature = "brp")]
    CompactionUnavailable,
}

impl fmt::Display for SubmitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Closed => "Agent 后台已开始关闭",
            Self::DuplicateOperation => "Agent 已接收相同编号的操作",
            Self::SessionRestricted(reason) => reason.message(),
            Self::SessionStopping => "会话正在停止后台工作。",
            #[cfg(feature = "brp")]
            Self::CompactionUnavailable => "只有空闲的已有会话可以主动压缩。",
        })
    }
}

impl std::error::Error for SubmitError {}

#[derive(Debug)]
pub enum SubmitChatError {
    Worker(SubmitError),
    SkillReference(SkillReferenceError),
    FileReference(FileReferenceError),
}

impl fmt::Display for SubmitChatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Worker(error) => error.fmt(f),
            Self::SkillReference(error) => error.fmt(f),
            Self::FileReference(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for SubmitChatError {}

struct LoginSignal {
    cancellation: CancellationToken,
    running: bool,
}

struct Shared {
    voices: PathBuf,
    expressions: ExpressionRequests,
    edits: Arc<ImageEdits>,
    account: AccountHandle,
    client: Arc<CodexClient>,
    logins: Mutex<HashMap<u64, LoginSignal>>,
    sessions: SessionManager,
    store: Arc<SessionStore>,
    projects: Arc<ProjectStore>,
    chat_files: FileCatalogs,
    skills: Arc<SkillLibrary>,
    memory: Arc<Memory>,
    memory_jobs: MemoryJobs,
    memory_schedule: MemorySchedule,
    mcp: Arc<McpServers>,
    tools: Arc<ToolRuntime>,
    shutdown: CancellationToken,
}

impl Shared {
    fn new(
        gpt_space: &Path,
        store: Arc<SessionStore>,
        projects: Arc<ProjectStore>,
        voice: Option<Voice>,
        deliver: Deliver,
    ) -> io::Result<Self> {
        let account = AccountHandle::default();
        let memory_events = Arc::clone(&deliver);
        let memory = Arc::new(Memory::open(gpt_space, move || {
            memory_events(WorkerEvent::MemoryPublished);
        })?);
        let memory_schedule = MemorySchedule::open(gpt_space)?;
        let skills = Arc::new(SkillLibrary::new(gpt_space));
        let world_events = Arc::clone(&deliver);
        let edit_events = Arc::clone(&deliver);
        let mcp = Arc::new(McpServers::new(gpt_space, move || {
            deliver(WorkerEvent::McpCatalogChanged)
        }));
        let client = Arc::new(CodexClient::new(account.clone()));
        let edits = Arc::new(ImageEdits::new(Arc::clone(&store), move || {
            edit_events(WorkerEvent::ImageEditUpdated);
        }));
        let tools = Arc::new(ToolRuntime::new(
            &skills,
            &mcp,
            &memory,
            gpt_space,
            &client,
            &edits,
            voice,
            Arc::new(move |request| world_events(WorkerEvent::WorldRequested(request))),
        ));
        let artifact_skills = Arc::clone(&skills);
        store.register_reply_artifact_skill_lookup(move |entry| {
            artifact_skills.read_reply_script(entry)
        });
        Ok(Self {
            voices: gpt_space.join("voices"),
            edits,
            expressions: ExpressionRequests::default(),
            client,
            account,
            logins: Mutex::default(),
            sessions: SessionManager::default(),
            store,
            projects,
            chat_files: FileCatalogs::default(),
            tools,
            mcp,
            skills,
            memory,
            memory_jobs: MemoryJobs::default(),
            memory_schedule,
            shutdown: CancellationToken::new(),
        })
    }

    fn logins(&self) -> MutexGuard<'_, HashMap<u64, LoginSignal>> {
        self.logins
            .lock()
            .unwrap_or_else(|_| panic!("Agent command lock was poisoned"))
    }

    fn skill_suggestions(&self) -> Vec<SkillSuggestion> {
        match self.skills.catalog() {
            Ok(catalog) => catalog
                .available_for_matching()
                .map(|skill| SkillSuggestion {
                    name: skill.name.to_owned(),
                    description: skill.description.to_owned(),
                    instructions_path: skill.instructions_path(),
                })
                .collect(),
            Err(error) => {
                tracing::error!(%error, "无法读取任务的 Skill 候选");
                Vec::new()
            }
        }
    }
}

pub struct Worker {
    shared: Arc<Shared>,
    sender: mpsc::UnboundedSender<WorkerCommand>,
    thread: Option<JoinHandle<Result<(), String>>>,
}

type Deliver = Arc<dyn Fn(WorkerEvent) + Send + Sync>;

impl Worker {
    pub fn spawn(
        gpt_space: &Path,
        store: Arc<SessionStore>,
        projects: Arc<ProjectStore>,
        voice_enabled: bool,
        deliver: impl Fn(WorkerEvent) + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let deliver: Deliver = Arc::new(deliver);
        let (voice, service) = voice_enabled.then(|| Voice::connect(gpt_space)).unzip();
        let shared = Arc::new(Shared::new(
            gpt_space,
            store,
            projects,
            voice,
            Arc::clone(&deliver),
        )?);
        let (sender, receiver) = mpsc::unbounded_channel();
        let thread_shared = Arc::clone(&shared);
        let thread = thread::Builder::new()
            .name("agentelier-agent".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap_or_else(|error| panic!("Unable to start Agent runtime: {error}"));
                debug!("Agent 后台线程已启动");
                let result = tokio::task::LocalSet::new().block_on(
                    &runtime,
                    run_worker(thread_shared, receiver, deliver, service),
                );
                drop(runtime);
                if let Err(error) = &result {
                    tracing::error!(%error, "Agent 后台未能确认收尾");
                }
                debug!("Agent 后台线程已结束");
                result
            })?;
        Ok(Self {
            shared,
            sender,
            thread: Some(thread),
        })
    }

    pub fn set_api_directory(&self, directory: Option<PathBuf>) {
        self.shared.client.set_api_directory(directory);
    }

    pub fn open_microphone(
        &self,
        mode: crate::MicrophoneMode,
        wake: impl Fn() -> bool + Sync + Send + 'static,
    ) -> std::io::Result<crate::Microphone> {
        crate::Microphone::open(
            self.shared.tools.voice.clone(),
            mode,
            self.shared.voices.clone(),
            wake,
        )
    }

    pub fn voice_sample(&self) -> Option<crate::VoiceSample> {
        self.shared.tools.voice.as_deref().and_then(Voice::sample)
    }

    pub fn doodle_cue(&self, session: Option<SessionId>) -> Option<crate::DoodleCue> {
        self.shared.tools.doodles().cue(session)
    }

    #[cfg(feature = "brp")]
    pub fn show_doodle(
        &self,
        session: Option<SessionId>,
        preview: crate::DoodlePreview,
    ) -> Result<(), String> {
        self.shared.tools.show_doodle(session, preview)
    }

    #[cfg(feature = "brp")]
    pub fn clear_doodles(&self) -> usize {
        self.shared.tools.doodles().clear(None)
    }

    #[cfg(feature = "brp")]
    pub fn doodle_state(&self) -> Vec<crate::DoodleLayer> {
        self.shared.tools.doodles().state()
    }

    #[cfg(feature = "brp")]
    pub fn doodle_snapshot(&self) -> Result<PathBuf, String> {
        let snapshot = self
            .shared
            .tools
            .doodles()
            .snapshot()
            .map_err(|error| error.message)?;
        let path =
            std::env::temp_dir().join(format!("agentelier-doodle-{}.png", uuid::Uuid::new_v4()));
        image::save_buffer(
            &path,
            &snapshot.rgba,
            snapshot.width,
            snapshot.height,
            image::ColorType::Rgba8,
        )
        .map_err(|error| error.to_string())?;
        Ok(path)
    }

    #[cfg(feature = "brp")]
    pub fn voice_preview(&self, arguments: &str) -> Result<(), String> {
        let voice = self.shared.tools.voice.as_deref().ok_or("未启用助手语音")?;
        crate::tools::voice_preview(voice, arguments)
    }

    #[cfg(feature = "brp")]
    pub fn voice_state(&self) -> &'static str {
        self.shared
            .tools
            .voice
            .as_deref()
            .map_or("disabled", Voice::state)
    }

    pub fn api_directory(&self) -> Option<PathBuf> {
        self.shared.client.api_directory()
    }

    pub fn mcp_catalog(&self) -> Result<Arc<McpCatalog>, String> {
        self.shared.mcp.catalog()
    }

    #[cfg(feature = "brp")]
    pub fn space_search(&self, query: crate::SpaceQuery) -> io::Result<crate::SpacePage> {
        self.shared.tools.space.search(query)
    }

    #[cfg(feature = "brp")]
    pub fn space_change(&self, change: crate::SpaceChange) -> io::Result<String> {
        crate::tools::space::local_change(&self.shared.tools.space, change)
    }

    pub fn skill_catalog(&self) -> io::Result<SkillCatalog> {
        self.shared.skills.catalog()
    }

    pub fn active_memory(&self) -> MemoryWiki {
        self.shared
            .memory
            .snapshot()
            .active(agentelier_agent_records::now())
    }

    pub fn scan_memory(&self) -> io::Result<Vec<MemoryScanRange>> {
        Ok(self
            .shared
            .memory
            .scan(&self.shared.store)?
            .into_iter()
            .map(MemoryScanRange::from)
            .collect())
    }

    pub fn memory_job_state(&self) -> MemoryJobState {
        self.shared.memory_jobs.state()
    }

    pub fn memory_schedule_status(&self) -> MemoryScheduleStatus {
        self.shared.memory_schedule.status()
    }

    pub fn extract_memory(&self) -> Result<Option<u64>, SubmitError> {
        let Some(started_at) = self.shared.memory_jobs.begin_extraction() else {
            return Ok(None);
        };
        if let Err(error) = self.submit(WorkerCommand::ExtractMemory { started_at }) {
            self.shared
                .memory_jobs
                .finish_extraction(started_at, Err(error.to_string()));
            return Err(error);
        }
        Ok(Some(started_at))
    }

    pub fn consolidate_memory(&self) -> Result<Option<u64>, SubmitError> {
        let Some(started_at) = self.shared.memory_jobs.begin_consolidation() else {
            return Ok(None);
        };
        if let Err(error) = self.submit(WorkerCommand::ConsolidateMemory { started_at }) {
            self.shared
                .memory_jobs
                .finish_consolidation(started_at, Err(error.to_string()));
            return Err(error);
        }
        Ok(Some(started_at))
    }

    pub fn publish_memory(&self, edits: Vec<MemoryEdit>) -> io::Result<MemoryWiki> {
        self.shared
            .memory
            .publish(edits)
            .map(|wiki| wiki.active(agentelier_agent_records::now()))
    }

    pub fn skills_revision(&self) -> u64 {
        self.shared.skills.revision()
    }

    pub fn resolve_skill_references(
        &self,
        text: &str,
    ) -> Result<Vec<SelectedSkill>, SkillReferenceError> {
        references::resolve(ReferenceText::new(text, &[]), || self.skill_catalog())
    }

    pub fn submit(&self, command: WorkerCommand) -> Result<(), SubmitError> {
        let mut logins = self.shared.logins();
        if self.shared.shutdown.is_cancelled() {
            return Err(SubmitError::Closed);
        }
        if let WorkerCommand::Login { operation_id, .. } = &command {
            let operation_id = *operation_id;
            let Entry::Vacant(entry) = logins.entry(operation_id) else {
                return Err(SubmitError::DuplicateOperation);
            };
            entry.insert(LoginSignal {
                cancellation: CancellationToken::new(),
                running: false,
            });
            if self.sender.send(command).is_err() {
                logins.remove(&operation_id);
                return Err(SubmitError::Closed);
            }
            return Ok(());
        }
        self.sender.send(command).map_err(|_| SubmitError::Closed)
    }

    pub fn query_chat_files(
        &self,
        operation_id: u64,
        scope: ChatFileScope,
    ) -> Result<ChatFileQuery, SubmitError> {
        let cancellation = CancellationToken::new();
        self.submit(WorkerCommand::QueryChatFiles {
            operation_id,
            scope,
            cancellation: cancellation.clone(),
        })?;
        Ok(ChatFileQuery::new(operation_id, cancellation))
    }

    pub fn submit_image_edit(
        &self,
        operation_id: u64,
        request: ImageEditRequest,
    ) -> Result<UserMessage, String> {
        let session = request.source.session;
        self.shared
            .store
            .chat_location(session)
            .map_err(|error| format!("无法读取来源会话：{error}"))?;
        let user = self.shared.edits.register(request)?;
        let id = user.id;
        if let Err(error) = self.submit_chat(
            operation_id,
            SessionTarget::Existing(session),
            user.clone(),
            &[],
            RequestCompaction::default(),
        ) {
            self.shared.edits.remove(id);
            return Err(error.to_string());
        }
        Ok(user)
    }

    pub fn image_edit_status(&self, id: MessageId) -> Option<ImageEditStatus> {
        self.shared.edits.status(id)
    }

    pub fn warm_expression_connection(&self) {
        if self.shared.expressions.reserve_warmup()
            && let Err(reason) = self.submit(WorkerCommand::WarmExpressionConnection)
        {
            debug!(%reason, "已跳过助手表情预连接");
        }
    }

    pub fn request_expression(
        &self,
        session: &agentelier_agent_session_store::Session,
        messages: &[MessageId],
    ) -> Option<crate::ExpressionRequest> {
        let (job, request) = self.shared.expressions.accepted(session, messages)?;
        self.submit(WorkerCommand::SelectExpression(job)).ok()?;
        Some(request)
    }

    pub fn submit_chat(
        &self,
        operation_id: u64,
        target: SessionTarget,
        user: UserMessage,
        files: &[FileReference],
        compaction: RequestCompaction,
    ) -> Result<(), SubmitChatError> {
        let _submissions = self.shared.logins();
        if self.shared.shutdown.is_cancelled() {
            return Err(SubmitChatError::Worker(SubmitError::Closed));
        }
        let id = target.id();
        #[cfg(feature = "brp")]
        if compaction.is_requested()
            && (!matches!(target, SessionTarget::Existing(_))
                || self.check_session_idle(id).is_err())
        {
            return Err(SubmitChatError::Worker(SubmitError::CompactionUnavailable));
        }
        let foreground = self.shared.sessions.context_state(id).0 != ContextPhase::Idle;
        if !self.shared.tools.allow_new_turn(id, foreground) {
            return Err(SubmitChatError::Worker(SubmitError::SessionStopping));
        }
        if let Some(first) = files.first() {
            let (directory, project_id) = match &target {
                SessionTarget::New(session) => (session.directory.clone(), session.project_id),
                SessionTarget::Existing(id) => {
                    if let Some(session) = self.shared.sessions.pending_new_session(*id) {
                        (session.directory.clone(), session.project_id)
                    } else {
                        self.shared.store.chat_location(*id).map_err(|error| {
                            SubmitChatError::FileReference(FileReferenceError {
                                relative_path: first.relative_path.clone(),
                                reason: format!("无法读取目标会话的工作目录：{error}"),
                            })
                        })?
                    }
                }
            };
            let scope = directory.map(|directory| ChatFileScope {
                directory,
                project_id,
            });
            chat_files::validate(scope, &self.shared.projects, &user.text, files)
                .map_err(SubmitChatError::FileReference)?;
        }
        let (queued, candidate) = if let Some(instructions) = self.shared.edits.instruction(user.id)
        {
            (QueuedUser::with_tool_instructions(user, instructions), None)
        } else {
            let references = ReferenceText::new(&user.text, files);
            let skills = references::resolve(references, || self.skill_catalog())
                .map_err(SubmitChatError::SkillReference)?;
            let mcp_references = self.shared.mcp.resolve_references(references);
            let candidate = (files.is_empty()
                && skills.is_empty()
                && mcp_references.is_empty()
                && user.microphone_wav.is_none()
                && user.screenshots.is_empty())
            .then_some(user.id);
            (QueuedUser::new(user, skills, mcp_references), candidate)
        };
        self.shared
            .sessions
            .enqueue(
                &self.shared.store,
                target,
                operation_id,
                queued,
                compaction,
                |target| self.sender.send(WorkerCommand::SubmitChat(target)).is_ok(),
            )
            .map_err(|error| {
                SubmitChatError::Worker(match error {
                    EnqueueError::WorkerUnavailable => SubmitError::Closed,
                    EnqueueError::Restricted(reason) => SubmitError::SessionRestricted(reason),
                })
            })?;
        self.shared.expressions.submitted(candidate);
        if let Some(voice) = &self.shared.tools.voice {
            voice.interrupt();
        }
        Ok(())
    }

    pub fn stop_reply(&self, id: SessionId) -> bool {
        let _submissions = self.shared.logins();
        use agentelier_agent_turns::StopRequest;
        let stopped_turn = match self.shared.sessions.stop(id) {
            StopRequest::Compacting => return false,
            StopRequest::Requested => true,
            StopRequest::NoActiveTurn => false,
        };
        let stopped_collaboration = self.shared.tools.request_collaboration_stop(id);
        self.shared
            .tools
            .stop_session(id, stopped_turn || stopped_collaboration)
    }

    pub fn tool_activity(&self) -> ToolActivity {
        self.shared.tools.tool_activity()
    }

    pub fn check_session_delete(&self, store: &SessionStore, id: SessionId) -> io::Result<()> {
        let _submissions = self.shared.logins();
        self.check_session_idle(id)?;
        store.check_delete(id)
    }

    pub fn delete_session(&self, store: &SessionStore, id: SessionId) -> io::Result<()> {
        let _submissions = self.shared.logins();
        self.check_session_idle(id)?;
        store.delete(id)?;
        self.shared.sessions.forget_context(id);
        self.shared.client.forget_session(&id.to_string());
        self.shared.tools.forget_session(id);
        Ok(())
    }

    fn check_session_idle(&self, id: SessionId) -> io::Result<()> {
        if self.shared.shutdown.is_cancelled()
            || self.shared.sessions.context_state(id).0 != ContextPhase::Idle
            || self.shared.tools.has_work(id)
        {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "会话仍有正在处理的工作。",
            ));
        }
        Ok(())
    }

    pub fn session_context(
        &self,
        store: &SessionStore,
        id: SessionId,
    ) -> io::Result<Option<ContextStatus>> {
        let Some((model, send_restriction)) = store.context_metadata(id)? else {
            return Ok(None);
        };
        let capacity = self.shared.client.find_model_capacity(&model);
        let (phase, current_tokens) = self.shared.sessions.context_state(id);
        Ok(Some(ContextStatus {
            model,
            capacity,
            current_tokens,
            phase,
            send_restriction,
        }))
    }

    pub fn cancel_login(&self, operation_id: u64) -> bool {
        let logins = self.shared.logins();
        let Some(signal) = logins.get(&operation_id) else {
            return false;
        };
        if signal.running {
            return self.shared.account.cancel_login(operation_id);
        }
        if signal.cancellation.is_cancelled() {
            return false;
        }
        signal.cancellation.cancel();
        true
    }

    pub fn begin_close(&self) {
        let _submissions = self.shared.logins();
        if !self.shared.shutdown.is_cancelled() {
            self.shared.shutdown.cancel();
            self.shared.sessions.stop_all();
            self.shared.tools.stop_all();
            debug!("Agent 已停止接单并请求所有会话收尾");
        }
    }

    pub fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    pub fn join(mut self) -> Result<(), String> {
        self.close_and_join()
    }

    fn close_and_join(&mut self) -> Result<(), String> {
        if let Some(thread) = self.thread.take() {
            self.begin_close();
            return thread
                .join()
                .unwrap_or_else(|_| panic!("Agent background thread panicked"));
        }
        Ok(())
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        drop(self.close_and_join());
    }
}

async fn run_worker(
    shared: Arc<Shared>,
    mut receiver: mpsc::UnboundedReceiver<WorkerCommand>,
    deliver: Deliver,
    service: Option<Service>,
) -> Result<(), String> {
    let mut tasks = JoinSet::new();
    let shutdown = shared.shutdown.clone();
    let notify = Arc::clone(&deliver);
    tasks.spawn_local(async move {
        tokio::select! {
            () = shutdown.cancelled() => (),
            result = agentelier_agent_codex_client::codex_update_available() => match result {
                Ok(true) => notify(WorkerEvent::CodexUpdateAvailable),
                Ok(false) => {}
                Err(error) => tracing::warn!(%error, "无法检查 Codex CLI 稳定版"),
            }
        }
    });
    if let Some(service) = service {
        let notify = Arc::clone(&deliver);
        let shutdown = shared.shutdown.clone();
        tasks.spawn_local(async move {
            if let Err(error) = service.run(shutdown).await {
                tracing::error!(%error, "助手语音服务失败");
                notify(WorkerEvent::VoiceFailed(error.to_string()));
            }
        });
    }
    let mut memory_ticks = tokio::time::interval(schedule::CHECK_INTERVAL);
    memory_ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            biased;
            () = shared.shutdown.cancelled() => break,
            Some(joined) = tasks.join_next(), if !tasks.is_empty() => {
                joined.unwrap_or_else(|reason| panic!("Agent worker task failed: {reason}"));
            }
            () = shared.tools.reap_ready() => {}
            command = receiver.recv() => {
                let Some(command) = command else { break };
                dispatch(command, &shared, &deliver, &mut tasks);
            }
            _ = memory_ticks.tick() => schedule_memory(&shared, &mut tasks).await,
        }
    }
    receiver.close();
    shared.account.cancel_active_login();
    while let Ok(command) = receiver.try_recv() {
        match command {
            WorkerCommand::AccessCredential(reply) => {
                drop(reply.send(Err(WorkerAccessError::Closed)))
            }
            WorkerCommand::SubmitChat(target) => shared.sessions.discard_unstarted(target.id()),
            WorkerCommand::ExtractMemory { started_at }
            | WorkerCommand::ConsolidateMemory { started_at } => {
                shared.memory_jobs.cancel(started_at);
            }
            _ => {}
        }
    }
    while let Some(joined) = tasks.join_next().await {
        joined
            .unwrap_or_else(|reason| panic!("Agent worker task failed during shutdown: {reason}"));
    }
    let processes = shared.tools.drain().await;
    let mut errors: Vec<_> = processes.err().into_iter().collect();
    if let Err(error) = shared.store.finish_shutdown() {
        errors.push(error.to_string());
    }
    shared.logins().clear();
    if errors.is_empty() {
        debug!("会话任务、进程和存储提交已全部收尾");
        Ok(())
    } else {
        Err(errors.join("；"))
    }
}

fn dispatch(
    command: WorkerCommand,
    shared: &Arc<Shared>,
    deliver: &Deliver,
    tasks: &mut JoinSet<()>,
) {
    let deliver = Arc::clone(deliver);
    match command {
        WorkerCommand::WarmExpressionConnection => {
            let shared = Arc::clone(shared);
            tasks.spawn_local(async move {
                let started = std::time::Instant::now();
                debug!("开始助手表情预连接");
                let result = tokio::select! {
                    biased;
                    () = shared.shutdown.cancelled() => {
                        debug!("退出时取消助手表情预连接");
                        return;
                    }
                    result = shared.client.warm_decisions_connection() => result,
                };
                let elapsed_ms = started.elapsed().as_millis();
                match result {
                    Ok(()) => {
                        shared.expressions.connected();
                        debug!(elapsed_ms, "助手表情预连接已完成");
                    }
                    Err(reason) => debug!(elapsed_ms, %reason, "助手表情预连接失败"),
                }
            });
        }
        WorkerCommand::SelectExpression(job) => {
            let shared = Arc::clone(shared);
            tasks.spawn_local(async move {
                job.run(&shared.client, &shared.shutdown, &shared.expressions)
                    .await;
            });
        }
        WorkerCommand::QueryChatFiles {
            operation_id,
            scope,
            cancellation,
        } => {
            let shared = Arc::clone(shared);
            tasks.spawn_blocking(move || {
                shared.chat_files.query(
                    &scope,
                    &shared.projects,
                    FileQueryListener {
                        id: operation_id,
                        cancellation,
                    },
                    &shared.shutdown,
                    |operation_id, update| {
                        deliver(WorkerEvent::ChatFilesUpdated {
                            operation_id,
                            update,
                        })
                    },
                );
            });
        }
        WorkerCommand::ExtractMemory { started_at } => {
            let shared = Arc::clone(shared);
            tasks.spawn_local(async move {
                let memory = Arc::clone(&shared.memory);
                let store = Arc::clone(&shared.store);
                let result = tokio::select! {
                    biased;
                    () = shared.shutdown.cancelled() => {
                        shared.memory_jobs.cancel(started_at);
                        return;
                    }
                    result = async {
                        let ranges = scan_for_memory(memory, store).await?;
                        observation::extract(&shared.client, &ranges).await
                    } => result,
                };
                if let Err(error) = &result {
                    tracing::error!(%error, "协作观察提取失败");
                }
                shared.memory_jobs.finish_extraction(started_at, result);
            });
        }
        WorkerCommand::ConsolidateMemory { started_at } => {
            start_memory_batch(tasks, Arc::clone(shared), started_at, None);
        }
        WorkerCommand::SubmitChat(target) => {
            let shared = Arc::clone(shared);
            tasks.spawn_local(async move {
                let before = shared.account.account_state();
                let suggestions = shared.skill_suggestions();
                let tools = shared.tools.session_tools(
                    target.id(),
                    Arc::clone(&shared.client),
                    &shared.shutdown,
                );
                let _ = shared
                    .sessions
                    .run(
                        &shared.client,
                        &shared.store,
                        target,
                        &shared.shutdown,
                        &tools,
                        suggestions,
                        {
                            let deliver = Arc::clone(&deliver);
                            let edits = Arc::clone(&shared.edits);
                            Arc::new(move |event| {
                                if let ChatEvent::Finished {
                                    session, discarded, ..
                                } = &event
                                {
                                    edits.finish_turn(session, discarded);
                                }
                                deliver(WorkerEvent::Chat(event));
                            })
                        },
                    )
                    .await;
                let after = shared.account.account_state();
                if before != after {
                    deliver(WorkerEvent::AccountChanged(after));
                }
            });
        }
        WorkerCommand::NameSession {
            session_id,
            operation_id,
            channel,
            model,
            first_message,
        } => {
            let shared = Arc::clone(shared);
            tasks.spawn_local(async move {
                debug!(operation_id, %session_id, ?channel, model, "开始生成会话名称");
                let before = shared.account.account_state();
                let result = tokio::select! {
                    biased;
                    () = shared.shutdown.cancelled() => {
                        debug!(operation_id, %session_id, "应用关闭，取消会话命名");
                        return;
                    }
                    result = shared.client.name_session(channel, &model, &first_message) => result,
                };
                let after = shared.account.account_state();
                if before != after {
                    deliver(WorkerEvent::AccountChanged(after));
                }
                debug!(operation_id, %session_id, success = result.is_ok(), "会话命名请求已结束");
                deliver(WorkerEvent::SessionNamed {
                    session_id,
                    operation_id,
                    result,
                });
            });
        }
        WorkerCommand::LoadModels => {
            let shared = Arc::clone(shared);
            tasks.spawn_local(async move {
                let before = shared.account.account_state();
                tokio::select! {
                    () = shared.shutdown.cancelled() => (),
                    result = shared.client.load_models() => {
                        let after = shared.account.account_state();
                        if before != after {
                            deliver(WorkerEvent::AccountChanged(after));
                        }
                        let ready = result.is_ok();
                        deliver(WorkerEvent::ModelsLoaded(result));
                        if ready {
                            tokio::select! {
                                () = shared.shutdown.cancelled() => (),
                                () = shared.client.warm_chat_connection() => (),
                            }
                        }
                    }
                }
            });
        }
        WorkerCommand::LoadCodexUsage { operation_id } => {
            let shared = Arc::clone(shared);
            tasks.spawn(async move {
                tracing::info!(operation_id, "开始读取 Codex 账号额度");
                let before = shared.account.account_state();
                let mut result = tokio::select! {
                    biased;
                    () = shared.shutdown.cancelled() => {
                        debug!(operation_id, "退出时取消 Codex 账号额度读取");
                        return;
                    }
                    result = shared.client.account_usage() => result,
                };
                let after = shared.account.account_state();
                if before != after {
                    deliver(WorkerEvent::AccountChanged(after));
                    result = Err("读取额度期间 Codex 登录已变化".to_owned());
                }
                match &result {
                    Ok(usage) => tracing::info!(
                        operation_id,
                        five_hour = usage.five_hour.is_some(),
                        week = usage.week.is_some(),
                        "已读取 Codex 账号额度"
                    ),
                    Err(error) => tracing::error!(operation_id, %error, "读取 Codex 账号额度失败"),
                }
                deliver(WorkerEvent::CodexUsageLoaded {
                    operation_id,
                    result,
                });
            });
        }
        WorkerCommand::Restore(directory) => {
            let account = shared.account.clone();
            tasks
                .spawn_blocking(move || deliver(WorkerEvent::Restored(account.restore(directory))));
        }
        WorkerCommand::Login {
            operation_id,
            directory,
        } => {
            let attempt = {
                let mut logins = shared.logins();
                let signal = logins
                    .get_mut(&operation_id)
                    .unwrap_or_else(|| panic!("Queued login lost its signal"));
                let attempt = shared.account.begin_login(
                    operation_id,
                    directory,
                    signal.cancellation.clone(),
                );
                signal.running = attempt.is_ok();
                attempt
            };
            let shared = Arc::clone(shared);
            tasks.spawn(async move {
                let result = match attempt {
                    Ok(attempt) => {
                        attempt
                            .run(|url| {
                                deliver(WorkerEvent::AuthorizationLink {
                                    operation_id,
                                    url: url.to_owned(),
                                });
                            })
                            .await
                    }
                    Err(reason) => Err(reason),
                };
                shared.logins().remove(&operation_id);
                if let Ok(summary) = &result {
                    deliver(WorkerEvent::AccountChanged(AccountState::SignedIn(
                        summary.clone(),
                    )));
                }
                deliver(WorkerEvent::LoginFinished {
                    operation_id,
                    result: result.map(drop),
                });
            });
        }
        WorkerCommand::AccessCredential(reply) => {
            let shared = Arc::clone(shared);
            tasks.spawn(async move {
                let before = shared.account.account_state();
                let result = tokio::select! {
                    biased;
                    () = shared.shutdown.cancelled() => Err(WorkerAccessError::Closed),
                    result = shared.account.access_credential() => result.map_err(WorkerAccessError::Access),
                };
                let after = shared.account.account_state();
                if before != after {
                    deliver(WorkerEvent::AccountChanged(after));
                }
                drop(reply.send(result));
            });
        }
    }
}

async fn scan_for_memory(
    memory: Arc<Memory>,
    store: Arc<SessionStore>,
) -> Result<Vec<agentelier_agent_session_store::SavedTurnRange>, String> {
    tokio::task::spawn_blocking(move || memory.scan(&store))
        .await
        .unwrap_or_else(|error| panic!("Memory scan task failed: {error}"))
        .map_err(|error| error.to_string())
}

fn start_memory_batch(
    tasks: &mut JoinSet<()>,
    shared: Arc<Shared>,
    started_at: u64,
    ranges: Option<Vec<agentelier_agent_session_store::SavedTurnRange>>,
) {
    if let Err(error) = shared.memory_schedule.record_start(started_at) {
        tracing::error!(%error, "无法保存长期记忆批次的启动时间");
        shared
            .memory_jobs
            .finish_consolidation(started_at, Err(error.to_string()));
        return;
    }
    tasks.spawn_local(async move {
        let result = tokio::select! {
            biased;
            () = shared.shutdown.cancelled() => {
                shared.memory_jobs.cancel(started_at);
                return;
            }
            result = async {
                let ranges = match ranges {
                    Some(ranges) => ranges,
                    None => scan_for_memory(Arc::clone(&shared.memory), Arc::clone(&shared.store)).await?,
                };
                consolidation::process(&shared.memory, &shared.store, &shared.client, &ranges).await
            } => result,
        };
        if let Err(error) = &result {
            tracing::error!(%error, "本批长期记忆整理失败");
        }
        shared.memory_jobs.finish_consolidation(started_at, result);
    });
}

async fn schedule_memory(shared: &Arc<Shared>, tasks: &mut JoinSet<()>) {
    if shared.memory_jobs.running() {
        return;
    }
    let ranges = match scan_for_memory(Arc::clone(&shared.memory), Arc::clone(&shared.store)).await
    {
        Ok(ranges) => ranges,
        Err(error) => {
            shared.memory_schedule.scan_failed(error);
            return;
        }
    };
    if !shared
        .memory_schedule
        .observe(&ranges, agentelier_agent_records::now())
        || shared.shutdown.is_cancelled()
        || !matches!(shared.account.account_state(), AccountState::SignedIn(_))
    {
        return;
    }
    if shared
        .sessions
        .while_idle(|| {
            if let Some(started_at) = shared.memory_jobs.begin_consolidation() {
                start_memory_batch(tasks, Arc::clone(shared), started_at, Some(ranges));
            }
        })
        .is_none()
    {
        shared.memory_schedule.waiting_for_chat();
    }
}
