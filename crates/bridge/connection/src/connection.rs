use crate::{
    ChatEvent, ChatFileQuery, ChatFileScope, ConnectionEvent, ContextStatus, DeliveryError,
    FileReference, McpCatalog, MemoryEdit, MemoryJobState, MemoryScanRange, MemoryScheduleStatus,
    MemoryWiki, MessageId, ProjectStore, ReplyUpdate, SelectedSkill, SessionId, SessionStore,
    SessionTarget, SkillCatalog, SkillReferenceError, SubmitChatError, SubmitError, UserMessage,
    WakeFailed,
};
use agentelier_agent_runtime::worker::{
    ImageEditRequest, ImageEditStatus, RequestCompaction, Worker, WorkerCommand,
};
use agentelier_bridge_delivery::ResultQueue;
use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

enum Queued {
    Event(ConnectionEvent),
    Progress(MessageId),
}

pub struct Connection {
    worker: Option<Worker>,
    results: ResultQueue<Queued>,
    progress: Arc<Mutex<HashMap<MessageId, ConnectionEvent>>>,
    next_operation: AtomicU64,
}

impl Connection {
    pub fn start(
        gpt_space: &Path,
        store: Arc<SessionStore>,
        projects: Arc<ProjectStore>,
        voice_enabled: bool,
        wake: impl Fn() -> Result<(), WakeFailed> + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let (results, deliver) = ResultQueue::channel(wake);
        let progress = Arc::new(Mutex::new(HashMap::new()));
        let pending = Arc::clone(&progress);
        let worker = Worker::spawn(gpt_space, store, projects, voice_enabled, move |event| {
            if let ConnectionEvent::Chat(ChatEvent::Progress { response, .. }) = &event {
                let id = *response;
                let mut progress = pending
                    .lock()
                    .unwrap_or_else(|_| panic!("Chat progress lock was poisoned"));
                match progress.entry(id) {
                    std::collections::hash_map::Entry::Vacant(slot) => {
                        slot.insert(event);
                        drop(progress);
                        deliver(Queued::Progress(id));
                    }
                    std::collections::hash_map::Entry::Occupied(mut slot) => {
                        if let ConnectionEvent::Chat(ChatEvent::Progress {
                            update: ReplyUpdate::Append(text),
                            ..
                        }) = &event
                        {
                            let ConnectionEvent::Chat(ChatEvent::Progress { update, .. }) =
                                slot.get_mut()
                            else {
                                unreachable!("Non-progress event queued for {id}")
                            };
                            update.append(text);
                        } else {
                            slot.insert(event);
                        }
                    }
                }
            } else {
                deliver(Queued::Event(event));
            }
        })?;
        Ok(Self {
            worker: Some(worker),
            results,
            progress,
            next_operation: AtomicU64::new(1),
        })
    }

    pub fn mcp_catalog(&self) -> Result<Arc<McpCatalog>, String> {
        self.worker().mcp_catalog()
    }

    pub fn open_microphone(
        &self,
        mode: crate::MicrophoneMode,
        wake: impl Fn() -> bool + Sync + Send + 'static,
    ) -> std::io::Result<crate::Microphone> {
        self.worker().open_microphone(mode, wake)
    }

    pub fn voice_sample(&self) -> Option<crate::VoiceSample> {
        self.worker().voice_sample()
    }

    pub fn doodle_cue(&self, session: Option<SessionId>) -> Option<crate::DoodleCue> {
        self.worker().doodle_cue(session)
    }

    #[cfg(feature = "brp")]
    pub fn show_doodle(
        &self,
        session: Option<SessionId>,
        preview: crate::DoodlePreview,
    ) -> Result<(), String> {
        self.worker().show_doodle(session, preview)
    }

    #[cfg(feature = "brp")]
    pub fn clear_doodles(&self) -> usize {
        self.worker().clear_doodles()
    }

    #[cfg(feature = "brp")]
    pub fn doodle_state(&self) -> Vec<crate::DoodleLayer> {
        self.worker().doodle_state()
    }

    #[cfg(feature = "brp")]
    pub fn doodle_snapshot(&self) -> Result<PathBuf, String> {
        self.worker().doodle_snapshot()
    }

    #[cfg(feature = "brp")]
    pub fn voice_preview(&self, arguments: &str) -> Result<(), String> {
        self.worker().voice_preview(arguments)
    }

    #[cfg(feature = "brp")]
    pub fn voice_state(&self) -> &'static str {
        self.worker().voice_state()
    }

    #[cfg(feature = "brp")]
    pub fn space_search(&self, query: crate::SpaceQuery) -> io::Result<crate::SpacePage> {
        self.worker().space_search(query)
    }

    #[cfg(feature = "brp")]
    pub fn space_change(&self, change: crate::SpaceChange) -> io::Result<String> {
        self.worker().space_change(change)
    }

    pub fn skill_catalog(&self) -> io::Result<SkillCatalog> {
        self.worker().skill_catalog()
    }

    pub fn active_memory(&self) -> MemoryWiki {
        self.worker().active_memory()
    }

    pub fn scan_memory(&self) -> io::Result<Vec<MemoryScanRange>> {
        self.worker().scan_memory()
    }

    pub fn memory_job_state(&self) -> MemoryJobState {
        self.worker().memory_job_state()
    }

    pub fn memory_schedule_status(&self) -> MemoryScheduleStatus {
        self.worker().memory_schedule_status()
    }

    pub fn extract_memory(&self) -> Result<Option<u64>, SubmitError> {
        self.worker().extract_memory()
    }

    pub fn consolidate_memory(&self) -> Result<Option<u64>, SubmitError> {
        self.worker().consolidate_memory()
    }

    pub fn publish_memory(&self, edits: Vec<MemoryEdit>) -> io::Result<MemoryWiki> {
        self.worker().publish_memory(edits)
    }

    pub fn skills_revision(&self) -> u64 {
        self.worker().skills_revision()
    }

    pub fn resolve_skill_references(
        &self,
        text: &str,
    ) -> Result<Vec<SelectedSkill>, SkillReferenceError> {
        self.worker().resolve_skill_references(text)
    }

    pub fn submit_image_edit(&self, request: ImageEditRequest) -> Result<UserMessage, String> {
        self.worker()
            .submit_image_edit(self.allocate_operation(), request)
    }

    pub fn image_edit_status(&self, id: MessageId) -> Option<ImageEditStatus> {
        self.worker().image_edit_status(id)
    }

    pub fn set_api_directory(&self, directory: Option<PathBuf>) {
        self.worker().set_api_directory(directory);
    }

    pub fn api_directory(&self) -> Option<PathBuf> {
        self.worker().api_directory()
    }

    pub fn restore(&self, directory: Option<PathBuf>) -> Result<(), SubmitError> {
        self.worker().submit(WorkerCommand::Restore(directory))
    }

    pub fn load_models(&self) -> Result<(), SubmitError> {
        self.worker().submit(WorkerCommand::LoadModels)
    }

    pub fn load_codex_usage(&self) -> Result<u64, SubmitError> {
        let operation_id = self.allocate_operation();
        self.worker()
            .submit(WorkerCommand::LoadCodexUsage { operation_id })?;
        Ok(operation_id)
    }

    fn allocate_operation(&self) -> u64 {
        self.next_operation
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .unwrap_or_else(|_| panic!("Bridge operation identifiers exhausted"))
    }

    pub fn query_chat_files(&self, scope: ChatFileScope) -> Result<ChatFileQuery, SubmitError> {
        self.worker()
            .query_chat_files(self.allocate_operation(), scope)
    }

    pub fn warm_expression_connection(&self) {
        self.worker().warm_expression_connection();
    }

    pub fn request_expression(
        &self,
        session: &crate::Session,
        messages: &[MessageId],
    ) -> Option<crate::ExpressionRequest> {
        self.worker().request_expression(session, messages)
    }

    pub fn submit_chat(
        &self,
        target: SessionTarget,
        user: UserMessage,
        files: &[FileReference],
    ) -> Result<(), SubmitChatError> {
        let operation_id = self.allocate_operation();
        self.worker().submit_chat(
            operation_id,
            target,
            user,
            files,
            RequestCompaction::Automatic,
        )
    }

    #[cfg(feature = "brp")]
    pub fn submit_compacting_chat(
        &self,
        target: SessionTarget,
        user: UserMessage,
        files: &[FileReference],
    ) -> Result<(), SubmitChatError> {
        self.worker().submit_chat(
            self.allocate_operation(),
            target,
            user,
            files,
            RequestCompaction::Requested,
        )
    }

    pub fn name_session(
        &self,
        session_id: crate::SessionId,
        channel: crate::ChatChannel,
        model: String,
        first_message: String,
    ) -> Result<u64, SubmitError> {
        let operation_id = self.allocate_operation();
        self.worker().submit(WorkerCommand::NameSession {
            session_id,
            operation_id,
            channel,
            model,
            first_message,
        })?;
        Ok(operation_id)
    }

    pub fn login(&self, directory: PathBuf) -> Result<u64, SubmitError> {
        let operation_id = self.allocate_operation();
        self.worker().submit(WorkerCommand::Login {
            operation_id,
            directory,
        })?;
        Ok(operation_id)
    }

    pub fn stop_reply(&self, id: SessionId) -> bool {
        self.worker().stop_reply(id)
    }

    pub fn tool_activity(&self) -> crate::ToolActivity {
        self.worker().tool_activity()
    }

    pub fn check_session_delete(&self, store: &SessionStore, id: SessionId) -> io::Result<()> {
        self.worker().check_session_delete(store, id)
    }

    pub fn delete_session(&self, store: &SessionStore, id: SessionId) -> io::Result<()> {
        self.worker().delete_session(store, id)
    }

    pub fn session_context(
        &self,
        store: &SessionStore,
        id: SessionId,
    ) -> io::Result<Option<ContextStatus>> {
        self.worker().session_context(store, id)
    }

    pub fn cancel_login(&self, operation_id: u64) -> bool {
        self.worker().cancel_login(operation_id)
    }

    pub fn try_receive(&self) -> Result<Option<ConnectionEvent>, DeliveryError> {
        Ok(self.results.try_receive()?.map(|queued| match queued {
            Queued::Event(event) => event,
            Queued::Progress(id) => self
                .progress
                .lock()
                .unwrap_or_else(|_| panic!("Chat progress lock was poisoned"))
                .remove(&id)
                .unwrap_or_else(|| panic!("Missing progress for chat operation {id}")),
        }))
    }

    pub fn take_delivery_error(&self) -> Option<DeliveryError> {
        self.results.take_error()
    }

    pub fn begin_close(&self) {
        self.results.begin_close(|| self.worker().begin_close());
    }

    pub fn is_finished(&self) -> bool {
        self.worker().is_finished()
    }

    pub fn join(mut self) -> Result<(), String> {
        self.close_and_join()
    }

    fn close_and_join(&mut self) -> Result<(), String> {
        if self.worker.is_some() {
            self.begin_close();
            let worker = self
                .worker
                .take()
                .unwrap_or_else(|| panic!("Bridge lost its worker"));
            return worker.join();
        }
        Ok(())
    }

    fn worker(&self) -> &Worker {
        self.worker
            .as_ref()
            .unwrap_or_else(|| panic!("Bridge worker was already joined"))
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        drop(self.close_and_join());
    }
}
