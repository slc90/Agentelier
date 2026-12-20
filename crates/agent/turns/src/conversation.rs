use crate::{
    QueuedUser, SkillSuggestion, ToolDeclarations, ToolDestination, ToolDispatcher,
    TurnDestination, skills::TaskInstructions, tools,
};
use agentelier_agent_codex_client::{
    CodexClient, ReplyError, ReplyOutput, RequestInput, RequestTools,
};
use agentelier_agent_context::{
    CHAT_DEVELOPER_MESSAGE, COMPUTER_TOOL, CompactionHistory, ContextUsage, EffectiveContext,
    MemoryTool, SPEAK_TOOL, TaskProgress,
};
use agentelier_agent_models::{AssistantMessage, AssistantPhase, ChatChannel, ModelCapacity};
use agentelier_agent_session_store::{
    self as sessions, Collaborator, MessageId, QUESTION_TOOL, Reply, ReplyStatus, RequestDelivery,
    ResponseResult, SendRestriction, Session, SessionId, SessionStore, TaskId, TaskOrigin,
    ToolCompletion, ToolTask, TurnId,
};
use std::{
    collections::{HashMap, HashSet, VecDeque, hash_map::Entry},
    hash::{BuildHasher, BuildHasherDefault, DefaultHasher},
    io,
    sync::{
        Arc, Mutex, MutexGuard, Weak,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

const COLLABORATION_GUIDANCE: &str = "\nWhen you delegate work, keep coordinating or post progress as commentary. Wait for all tasks you assigned this turn, including queued follow-ups. Use their saved results in your final answer, including relevant failures or interruptions. Start delegation before writing your final answer.";

pub enum SessionTarget {
    New(Arc<Session>),
    Existing(SessionId),
}

impl SessionTarget {
    pub fn id(&self) -> SessionId {
        match self {
            Self::New(session) => session.id,
            Self::Existing(id) => *id,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub enum RequestCompaction {
    #[default]
    Automatic,
    #[cfg(feature = "brp")]
    Requested,
}

impl RequestCompaction {
    pub fn is_requested(self) -> bool {
        match self {
            Self::Automatic => false,
            #[cfg(feature = "brp")]
            Self::Requested => true,
        }
    }
}

pub enum ReplyUpdate {
    Replace(Vec<AssistantMessage>),
    Append(String),
}

impl ReplyUpdate {
    pub fn append(&mut self, text: &str) {
        match self {
            Self::Replace(messages) => messages
                .last_mut()
                .unwrap_or_else(|| panic!("Missing streaming message"))
                .text
                .push_str(text),
            Self::Append(delta) => delta.push_str(text),
        }
    }
}

pub enum ChatEvent {
    SpeechProgress {
        session: SessionId,
        call_id: String,
        text: String,
    },
    SessionUpdated {
        session: Arc<Session>,
    },
    TurnStarted {
        session: SessionId,
        turn: TurnId,
        operation_id: u64,
    },
    Accepted {
        session: Arc<Session>,
        messages: Vec<MessageId>,
        first: bool,
    },
    CompactionStarted {
        session: SessionId,
        turn: TurnId,
        compaction: MessageId,
    },
    CompactionFinished {
        session: SessionId,
        turn: TurnId,
        compaction: MessageId,
        result: Result<(), String>,
    },
    ResponseStarted {
        session: SessionId,
        turn: TurnId,
        response: MessageId,
    },
    ResponseRejected {
        session: SessionId,
        response: MessageId,
    },
    Progress {
        session: SessionId,
        response: MessageId,
        update: ReplyUpdate,
        reconnecting: Option<String>,
    },
    ResponseRecorded {
        session: Arc<Session>,
        response: MessageId,
        has_speech: bool,
        using_tools: bool,
    },
    Finished {
        operation_id: u64,
        session: Arc<Session>,
        status: ReplyStatus,
        discarded: Vec<MessageId>,
    },
    BackgroundStopUnconfirmed {
        session: SessionId,
        reason: String,
    },
}

struct SessionRuntime {
    new_session: Option<Arc<Session>>,
    operation_id: u64,
    stop: CancellationToken,
    queue: VecDeque<QueuedUser>,
    queued_users: watch::Sender<bool>,
    phase: ContextPhase,
    compaction: RequestCompaction,
}

pub enum StopRequest {
    NoActiveTurn,
    Requested,
    Compacting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContextPhase {
    Idle,
    Preparing,
    Compacting,
    Responding,
    UsingTools,
}

pub struct ContextStatus {
    pub model: String,
    pub capacity: Option<ModelCapacity>,
    pub current_tokens: Option<u64>,
    pub phase: ContextPhase,
    pub send_restriction: Option<SendRestriction>,
}

struct PreparedRequest {
    usage: ContextUsage,
    compaction: RequestCompaction,
    tools: RequestTools,
    messages: Vec<MessageId>,
    submitted_at: Option<Instant>,
}

pub enum EnqueueError {
    WorkerUnavailable,
    Restricted(SendRestriction),
}

pub struct Conversation {
    state: Mutex<ConversationState>,
    updates: watch::Sender<()>,
    writes: Arc<tokio::sync::Mutex<()>>,
}

struct ConversationState {
    session: Arc<Session>,
    request_in_flight: bool,
}

impl Conversation {
    pub fn open(store: &SessionStore, target: SessionTarget) -> Self {
        let session = match target {
            SessionTarget::New(session) => {
                store.create_session(&session);
                session
            }
            SessionTarget::Existing(id) => Arc::new(sessions::expect_execution(
                id,
                "conversation_open",
                store.load(id),
            )),
        };
        Self {
            state: Mutex::new(ConversationState {
                session,
                request_in_flight: false,
            }),
            updates: watch::channel(()).0,
            writes: Arc::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, ConversationState> {
        self.state
            .lock()
            .unwrap_or_else(|_| panic!("Conversation lock was poisoned"))
    }

    pub fn snapshot(&self) -> Arc<Session> {
        Arc::clone(&self.state().session)
    }

    pub(crate) fn subscribe(&self) -> watch::Receiver<()> {
        self.updates.subscribe()
    }

    pub(crate) fn commit<R>(&self, update: impl FnOnce(&mut Session) -> R) -> (R, Arc<Session>) {
        let mut state = self.state();
        let result = update(Arc::make_mut(&mut state.session));
        self.updates.send_replace(());
        (result, Arc::clone(&state.session))
    }

    pub(crate) async fn persist<R: Send + 'static>(
        self: &Arc<Self>,
        store: &Arc<SessionStore>,
        operation: impl FnOnce(&Conversation, &SessionStore) -> R + Send + 'static,
    ) -> R {
        // Queue before entering the blocking pool so scheduling cannot reorder writes.
        let permit = Arc::clone(&self.writes).lock_owned().await;
        let owner = Arc::clone(self);
        let store = Arc::clone(store);
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            operation(&owner, &store)
        })
        .await
        .unwrap_or_else(|error| panic!("Conversation write failed: {error}"))
    }

    pub fn record_tool_task(&self, store: &SessionStore, task: ToolTask) -> io::Result<()> {
        self.commit(|session| store.record_tool_task(session, task))
            .0
    }

    pub fn start_tool_execution(
        &self,
        store: &SessionStore,
        origin: &TaskOrigin,
    ) -> io::Result<()> {
        self.commit(|session| store.start_tool_execution(session, origin))
            .0
    }

    pub(crate) fn queue_tool_execution(
        &self,
        store: &SessionStore,
        origin: &TaskOrigin,
    ) -> io::Result<()> {
        self.commit(|session| store.queue_tool_execution(session, origin))
            .0
    }

    pub fn receive_tool_completion(
        &self,
        store: &SessionStore,
        completion: ToolCompletion,
    ) -> io::Result<()> {
        let mut state = self.state();
        let append = !state.request_in_flight;
        let session = Arc::make_mut(&mut state.session);
        let result = store.save_tool_completion(session, completion, append);
        self.updates.send_replace(());
        result
    }

    fn refresh_before_request(&self, store: &SessionStore) -> io::Result<Arc<Session>> {
        let mut state = self.state();
        assert!(
            !state.request_in_flight,
            "Cannot refresh during an in-flight request"
        );
        store.flush_tool_outputs(Arc::make_mut(&mut state.session))?;
        Ok(Arc::clone(&state.session))
    }

    async fn start_request(
        self: &Arc<Self>,
        store: &Arc<SessionStore>,
        context: &EffectiveContext,
        request: MessageId,
        include_memory: bool,
    ) -> Vec<TaskId> {
        let included: HashSet<_> = context
            .items()
            .iter()
            .filter(|item| item["type"] == "function_call_output")
            .filter_map(|item| item["id"].as_str())
            .map(str::to_owned)
            .collect();
        self.persist(store, move |owner, store| {
            let mut state = owner.state();
            assert!(
                !state.request_in_flight,
                "Conversation already has an in-flight request"
            );
            let session = &state.session;
            let outputs: Vec<_> = session
                .tool_outputs()
                .iter()
                .filter(|output| {
                    let task = &session.tool_tasks()[&output.origin.task];
                    task.delivery != RequestDelivery::Succeeded
                        && (include_memory
                            || (MemoryTool::from_name(&task.name).is_none()
                                && task.name != QUESTION_TOOL))
                        && included.contains(output.wire_id().as_str())
                })
                .map(|output| output.origin.task)
                .collect();
            if !outputs.is_empty() {
                sessions::expect_execution(
                    session.id,
                    "tool_outputs_in_request",
                    store.record_tool_delivery(
                        Arc::make_mut(&mut state.session),
                        request,
                        outputs.clone(),
                        RequestDelivery::Included,
                    ),
                );
            }
            state.request_in_flight = true;
            outputs
        })
        .await
    }

    async fn finish_request(
        self: &Arc<Self>,
        store: &Arc<SessionStore>,
        request: MessageId,
        outputs: Vec<TaskId>,
        succeeded: bool,
    ) -> io::Result<Arc<Session>> {
        self.persist(store, move |owner, store| {
            let mut state = owner.state();
            assert!(
                state.request_in_flight,
                "Conversation has no in-flight request to finish"
            );
            state.request_in_flight = false;
            let session = Arc::make_mut(&mut state.session);
            let delivery = if succeeded {
                RequestDelivery::Succeeded
            } else {
                RequestDelivery::Unknown
            };
            store.record_tool_delivery(session, request, outputs, delivery)?;
            store.flush_tool_outputs(session)?;
            Ok(Arc::clone(&state.session))
        })
        .await
    }
}

#[derive(Default)]
pub struct SessionManager {
    finishing: AtomicUsize,
    sessions: Mutex<HashMap<SessionId, SessionRuntime>>,
    context_usage: Mutex<HashMap<SessionId, u64>>,
    conversations: Mutex<HashMap<SessionId, Weak<Conversation>>>,
}

impl SessionManager {
    pub fn while_idle<R>(&self, operation: impl FnOnce() -> R) -> Option<R> {
        let sessions = self.sessions();
        if sessions.is_empty() && self.finishing.load(Ordering::Acquire) == 0 {
            Some(operation())
        } else {
            None
        }
    }
    fn sessions(&self) -> MutexGuard<'_, HashMap<SessionId, SessionRuntime>> {
        self.sessions
            .lock()
            .unwrap_or_else(|_| panic!("Session manager lock was poisoned"))
    }

    async fn conversation(
        &self,
        store: &Arc<SessionStore>,
        target: SessionTarget,
    ) -> Arc<Conversation> {
        let id = target.id();
        {
            let mut conversations = self
                .conversations
                .lock()
                .unwrap_or_else(|_| panic!("Conversation registry lock was poisoned"));
            conversations.retain(|_, owner| owner.strong_count() != 0);
            if let Some(owner) = conversations.get(&id).and_then(Weak::upgrade) {
                return owner;
            }
        }
        let store = Arc::clone(store);
        let owner =
            tokio::task::spawn_blocking(move || Arc::new(Conversation::open(&store, target)))
                .await
                .unwrap_or_else(|error| panic!("Cannot open session {id}: {error}"));
        self.conversations
            .lock()
            .unwrap_or_else(|_| panic!("Conversation registry lock was poisoned"))
            .insert(id, Arc::downgrade(&owner));
        owner
    }

    pub fn pending_new_session(&self, id: SessionId) -> Option<Arc<Session>> {
        self.sessions().get(&id)?.new_session.clone()
    }

    pub fn enqueue(
        &self,
        store: &SessionStore,
        target: SessionTarget,
        operation_id: u64,
        user: QueuedUser,
        compaction: RequestCompaction,
        wake: impl FnOnce(SessionTarget) -> bool,
    ) -> Result<(), EnqueueError> {
        let id = target.id();
        if matches!(target, SessionTarget::Existing(_))
            && let Some(reason) = sessions::expect_execution(
                id,
                "context_send_restriction",
                store.persisted_send_restriction(id),
            )
        {
            return Err(EnqueueError::Restricted(reason));
        }
        let mut sessions = self.sessions();
        match sessions.entry(id) {
            Entry::Occupied(mut slot) => {
                let runtime = slot.get_mut();
                if compaction.is_requested() {
                    runtime.compaction = compaction;
                }
                runtime.queue.push_back(user);
                runtime.queued_users.send_replace(true);
                Ok(())
            }
            Entry::Vacant(slot) => {
                let new_session = match &target {
                    SessionTarget::New(session) => Some(Arc::clone(session)),
                    SessionTarget::Existing(_) => None,
                };
                if !wake(target) {
                    return Err(EnqueueError::WorkerUnavailable);
                }
                slot.insert(SessionRuntime {
                    new_session,
                    operation_id,
                    stop: CancellationToken::new(),
                    queue: VecDeque::from([user]),
                    queued_users: watch::channel(true).0,
                    phase: ContextPhase::Preparing,
                    compaction,
                });
                Ok(())
            }
        }
    }

    fn boundary(&self, id: SessionId, status: ReplyStatus, model_continues: bool) -> TurnBoundary {
        let mut sessions = self.sessions();
        let Entry::Occupied(mut slot) = sessions.entry(id) else {
            panic!("Active session {id} disappeared");
        };
        let runtime = slot.get_mut();
        if status == ReplyStatus::Stopped || runtime.stop.is_cancelled() {
            return TurnBoundary::Stop;
        }
        if status == ReplyStatus::Completed && (model_continues || !runtime.queue.is_empty()) {
            return TurnBoundary::Continue;
        }
        let ending = TurnEnd::new(slot.get_mut(), status);
        self.finishing.fetch_add(1, Ordering::Release);
        slot.remove();
        TurnBoundary::Finished(ending)
    }

    fn end(&self, id: SessionId, status: ReplyStatus) -> TurnEnd {
        let mut sessions = self.sessions();
        let Entry::Occupied(mut slot) = sessions.entry(id) else {
            panic!("Active session {id} disappeared");
        };
        let ending = TurnEnd::new(slot.get_mut(), status);
        self.finishing.fetch_add(1, Ordering::Release);
        slot.remove();
        ending
    }

    async fn stop_and_end(
        &self,
        id: SessionId,
        destination: &TurnDestination,
        tools: &impl ToolDispatcher,
    ) -> TurnEnd {
        let status = match tools.finish_stopping(destination).await {
            Ok(()) => ReplyStatus::Stopped,
            Err(reason) => ReplyStatus::Failed(reason),
        };
        self.end(id, status)
    }

    fn begin_compaction(&self, id: SessionId) -> bool {
        let mut sessions = self.sessions();
        let runtime = sessions
            .get_mut(&id)
            .unwrap_or_else(|| panic!("Active session {id} disappeared"));
        if runtime.stop.is_cancelled() {
            return false;
        }
        runtime.phase = ContextPhase::Compacting;
        true
    }

    fn set_phase(&self, id: SessionId, phase: ContextPhase) {
        self.sessions()
            .get_mut(&id)
            .unwrap_or_else(|| panic!("Active session {id} disappeared"))
            .phase = phase;
    }

    fn context_usage(&self) -> MutexGuard<'_, HashMap<SessionId, u64>> {
        self.context_usage
            .lock()
            .unwrap_or_else(|_| panic!("Session context usage lock was poisoned"))
    }

    fn update_usage(&self, id: SessionId, current_tokens: u64) {
        self.context_usage().insert(id, current_tokens);
    }

    pub fn forget_context(&self, id: SessionId) {
        self.context_usage().remove(&id);
    }

    pub fn context_state(&self, id: SessionId) -> (ContextPhase, Option<u64>) {
        let phase = self
            .sessions()
            .get(&id)
            .map_or(ContextPhase::Idle, |runtime| runtime.phase);
        (phase, self.context_usage().get(&id).copied())
    }

    fn prepare(
        &self,
        session: &Session,
        context: &mut EffectiveContext,
        instructions: &TaskInstructions,
        tools: &impl ToolDispatcher,
    ) -> (PreparedRequest, ToolDeclarations) {
        let id = session.id;
        let mut declarations = tools.declarations(session);
        let mut sessions = self.sessions();
        let runtime = sessions
            .get_mut(&id)
            .unwrap_or_else(|| panic!("Active session {id} disappeared"));
        runtime.phase = ContextPhase::Preparing;
        let queue = &runtime.queue;
        let base_tool_count = tools.select_tools(session, &mut declarations);
        let encoding = Instant::now();
        let tools = RequestTools::new(&declarations.items, base_tool_count, |name| {
            declarations.persistent.contains(name)
        });
        context.set_tool_bytes(tools.declaration_bytes());
        tracing::debug!(session = %id, tools = declarations.items.len(), prepare_us = encoding.elapsed().as_micros(), "已计算请求工具预算");
        let usage = context.measure_with_task_instructions(
            queue.iter().map(|entry| &entry.user),
            instructions.active_bytes(),
            instructions.queued_bytes(queue),
        );
        self.update_usage(id, usage.current);
        (
            PreparedRequest {
                usage,
                compaction: std::mem::take(&mut runtime.compaction),
                tools,
                messages: queue.iter().map(|entry| entry.user.id).collect(),
                submitted_at: queue.front().map(|entry| entry.submitted_at),
            },
            declarations,
        )
    }

    fn take_prepared(&self, id: SessionId, prepared: &PreparedRequest) -> Vec<QueuedUser> {
        let mut sessions = self.sessions();
        let runtime = sessions
            .get_mut(&id)
            .unwrap_or_else(|| panic!("Active session {id} disappeared"));
        let queue = &mut runtime.queue;
        assert!(
            queue
                .iter()
                .take(prepared.messages.len())
                .map(|entry| entry.user.id)
                .eq(prepared.messages.iter().copied()),
            "Session {id} prepared messages no longer match its queue"
        );
        let prepared = queue.drain(..prepared.messages.len()).collect();
        runtime.queued_users.send_replace(!queue.is_empty());
        prepared
    }

    pub fn stop(&self, id: SessionId) -> StopRequest {
        let sessions = self.sessions();
        let Some(runtime) = sessions.get(&id) else {
            return StopRequest::NoActiveTurn;
        };
        if runtime.phase == ContextPhase::Compacting {
            return StopRequest::Compacting;
        }
        if !runtime.stop.is_cancelled() {
            runtime.stop.cancel();
            tracing::debug!(session = %id, operation_id = runtime.operation_id, "已请求停止会话轮次");
            return StopRequest::Requested;
        }
        StopRequest::NoActiveTurn
    }

    pub fn stop_all(&self) {
        for runtime in self.sessions().values() {
            runtime.stop.cancel();
        }
    }

    pub fn discard_unstarted(&self, id: SessionId) {
        self.sessions().remove(&id);
    }

    pub async fn run_delegated(
        client: &CodexClient,
        store: &Arc<SessionStore>,
        target: SessionTarget,
        stop: &CancellationToken,
        tools: &impl ToolDispatcher,
        user: QueuedUser,
        history: Option<Vec<serde_json::Value>>,
    ) -> Option<(Arc<Session>, ReplyStatus)> {
        let manager = Self::default();
        let id = target.id();
        let target = match (target, history) {
            (SessionTarget::New(mut session), Some(history)) => {
                let store = Arc::clone(store);
                tokio::task::spawn_blocking(move || {
                    store.create_session(&session);
                    let covered = Arc::clone(&session);
                    store.save_checkpoint(Arc::make_mut(&mut session), &covered, &history, None);
                })
                .await
                .unwrap_or_else(|error| panic!("Cannot seed delegated history {id}: {error}"));
                SessionTarget::Existing(id)
            }
            (target, None) => target,
            (SessionTarget::Existing(_), Some(_)) => panic!("Cannot reseed delegated history {id}"),
        };
        if matches!(target, SessionTarget::Existing(_))
            && let Some(reason) = sessions::expect_execution(
                id,
                "delegated_send_restriction",
                store.persisted_send_restriction(id),
            )
        {
            let session = Arc::new(sessions::expect_execution(
                id,
                "restricted_delegated_history",
                store.load(id),
            ));
            return Some((session, ReplyStatus::Failed(reason.message().to_owned())));
        }
        manager.sessions().insert(
            id,
            SessionRuntime {
                new_session: None,
                operation_id: 0,
                stop: stop.clone(),
                queue: VecDeque::from([user]),
                queued_users: watch::channel(true).0,
                phase: ContextPhase::Preparing,
                compaction: RequestCompaction::Automatic,
            },
        );
        manager
            .run(
                client,
                store,
                target,
                stop,
                tools,
                Vec::new(),
                Arc::new(|_| {}),
            )
            .await
    }

    pub async fn run<T: ToolDispatcher>(
        &self,
        client: &CodexClient,
        store: &Arc<SessionStore>,
        target: SessionTarget,
        shutdown: &CancellationToken,
        tools: &T,
        suggestions: Vec<SkillSuggestion>,
        deliver: Arc<dyn Fn(ChatEvent) + Send + Sync>,
    ) -> Option<(Arc<Session>, ReplyStatus)> {
        let id = target.id();
        if shutdown.is_cancelled() {
            self.discard_unstarted(id);
            return None;
        }
        let (operation_id, stop, queued_users) = {
            let sessions = self.sessions();
            let runtime = sessions
                .get(&id)
                .unwrap_or_else(|| panic!("Queued session {id} has no runtime"));
            (
                runtime.operation_id,
                runtime.stop.clone(),
                runtime.queued_users.subscribe(),
            )
        };
        let conversation = self.conversation(store, target).await;
        let (session, mut context, turn) = conversation
            .persist(store, |conversation, store| {
                let session = conversation.snapshot();
                let context = EffectiveContext::load(store, &session);
                let (turn, _) = conversation.commit(|session| store.start_turn(session));
                (session, context, turn)
            })
            .await;
        let mut first = session.turns.iter().all(|turn| turn.first_user().is_none());
        let capacity = client.model_capacity(&session.selection.model);
        tracing::debug!(session = %id, model = %session.selection.model, ?capacity, "已选定会话上下文容量");
        let mut instructions = TaskInstructions::new(suggestions);
        let gate_final = tools.is_main_assistant();
        let developer_message = |session: &Session| {
            let guidance = tools.developer_guidance(&session.selection);
            let collaboration = if gate_final {
                COLLABORATION_GUIDANCE
            } else {
                ""
            };
            format!("{CHAT_DEVELOPER_MESSAGE}\n\n{guidance}{collaboration}")
        };
        if gate_final
            && session.channel == ChatChannel::Codex
            && session.selection.effort == "persistent"
        {
            instructions.add_persistent(client.persistent_settings(&session.selection.model));
        }
        let questions = stop.child_token();
        let _cancel_questions = questions.clone().drop_guard();
        let mut visible_outputs = session.tool_outputs().len();
        let destination = TurnDestination {
            conversation: Arc::clone(&conversation),
            store: Arc::clone(store),
            deliver: Arc::clone(&deliver),
            queued_users,
        };
        deliver(ChatEvent::TurnStarted {
            session: id,
            turn,
            operation_id,
        });
        tools.prepare_turn(&stop).await;
        let mut awaiting_text_since = None;
        let mut rejected: Option<(Arc<Session>, u64)> = None;
        let reply_turn = agentelier_agent_codex_client::ReplyTurn::new(id.to_string());
        let ending = loop {
            let preparing = Instant::now();
            if stop.is_cancelled() {
                break self.stop_and_end(id, &destination, tools).await;
            }
            let received = match tools.receive_collaboration(&destination, turn) {
                Ok(received) => received,
                Err(reason) => break self.end(id, ReplyStatus::Failed(reason)),
            };
            let mut session = match conversation
                .persist(store, Conversation::refresh_before_request)
                .await
            {
                Ok(session) => session,
                Err(reason) => {
                    break self.end(
                        id,
                        ReplyStatus::Failed(format!("工具结果交付失败：{reason}")),
                    );
                }
            };
            if let Some(reason) = session.tool_delivery_error() {
                break self.end(id, ReplyStatus::Failed(reason.to_owned()));
            }
            let recovering = rejected.is_some();
            let mut replay_tokens = 0;
            if let Some((covered, reserved)) = rejected.take() {
                // Leave the rejected batch in the journal suffix. It has already been accepted.
                session = covered;
                context = EffectiveContext::load(store, &session);
                visible_outputs = session.tool_outputs().len();
                replay_tokens = reserved;
            } else if received || visible_outputs != session.tool_outputs().len() {
                if received {
                    context = EffectiveContext::load(store, &session);
                } else {
                    context.refresh_tool_outputs(store, &session, visible_outputs);
                }
                visible_outputs = session.tool_outputs().len();
            }
            if stop.is_cancelled() {
                break self.stop_and_end(id, &destination, tools).await;
            }
            let mut included_delegations = if gate_final {
                context.include_delegation_results(&session, turn)
            } else {
                HashSet::new()
            };
            tools.refresh_memory(&mut context, turn);
            instructions.refresh_time(false);
            let (mut prepared, mut declarations) =
                self.prepare(&session, &mut context, &instructions, tools);
            if stop.is_cancelled() || shutdown.is_cancelled() {
                break self.stop_and_end(id, &destination, tools).await;
            }
            tracing::debug!(session = %id, %turn, current_tokens = prepared.usage.current,
                projected_tokens = prepared.usage.projected, tool_tokens = context.tool_tokens(),
                prepare_ms = preparing.elapsed().as_millis(),
                "已估算普通请求上下文");
            let requested = prepared.compaction.is_requested();
            let threshold = capacity.auto_compact.min(capacity.effective);
            if requested
                || recovering
                || (prepared.usage.projected >= threshold && !context.checkpoint_items().is_empty())
            {
                if !self.begin_compaction(id) {
                    break self.stop_and_end(id, &destination, tools).await;
                }
                let compaction = MessageId::new_v4();
                let before = prepared.usage.current;
                let pending_tools = session
                    .tool_tasks()
                    .values()
                    .filter(|task| task.output_id.is_none())
                    .count();
                tracing::info!(session = %id, %turn, %compaction, channel = ?session.channel, requested, recovering, pending_tools, current_tokens = before,
                    projected_tokens = prepared.usage.projected, threshold,
                    "开始压缩会话上下文");
                deliver(ChatEvent::CompactionStarted {
                    session: id,
                    turn,
                    compaction,
                });
                let outputs = conversation
                    .start_request(store, &context, compaction, false)
                    .await;
                let compact_message = developer_message(&session);
                let mut history = CompactionHistory::new(&context, &session);
                let result = tokio::select! {
                    biased;
                    () = stop.cancelled() => None,
                    () = shutdown.cancelled() => None,
                    result = compact(client, &session, &compact_message, instructions.persistent_blocks(), &prepared.tools, &mut history) => Some(result),
                };
                let Some(result) = result else {
                    if let Err(error) = conversation
                        .finish_request(store, compaction, outputs, false)
                        .await
                    {
                        tracing::error!(session = %id, %error, "停止压缩时工具结果交付失败");
                    }
                    break self.stop_and_end(id, &destination, tools).await;
                };
                let summary = match result {
                    Ok(summary) => summary,
                    Err(error) => {
                        let delivery = conversation
                            .finish_request(store, compaction, outputs, false)
                            .await;
                        tracing::error!(session = %id, %turn, %compaction, %error,
                            before_tokens = before, "会话上下文压缩失败");
                        let reason = match delivery {
                            Ok(_) => format!("上下文压缩失败：{error}"),
                            Err(reason) => {
                                format!("上下文压缩失败：{error}。工具结果交付失败：{reason}")
                            }
                        };
                        self.set_phase(id, ContextPhase::Preparing);
                        deliver(ChatEvent::CompactionFinished {
                            session: id,
                            turn,
                            compaction,
                            result: Err(reason.clone()),
                        });
                        break self.end(id, ReplyStatus::Failed(reason));
                    }
                };
                let progress = TaskProgress::snapshot(&session);
                instructions.progress = progress.as_ref().map(|snapshot| snapshot.render());
                instructions.refresh_time(true);
                // Reserve the latest queue, excluding reasoning folded into the summary.
                let reserved = {
                    let sessions = self.sessions();
                    let queue = &sessions[&id].queue;
                    EffectiveContext::task_instruction_tokens(
                        instructions.active_bytes() + instructions.queued_bytes(queue),
                    ) + EffectiveContext::pending_user_tokens(queue.iter().map(|entry| &entry.user))
                        + replay_tokens
                };
                let rebuilt =
                    history.rebuild(summary, threshold.saturating_sub(reserved + 1), progress);
                instructions.progress = rebuilt.temporary_progress;
                let archived_progress = rebuilt.archived_progress;
                let mut replacement = rebuilt.context;
                replacement.set_tool_bytes(prepared.tools.declaration_bytes());
                tools.refresh_memory(&mut replacement, turn);
                let after = replacement.measure([]).current;
                let restriction =
                    (after >= threshold).then_some(SendRestriction::ContextAtCapacity);
                let covered = Arc::clone(&session);
                let replacement = conversation
                    .persist(store, move |conversation, store| {
                        conversation.commit(|session| {
                            store.save_checkpoint(
                                session,
                                &covered,
                                replacement.checkpoint_items(),
                                restriction,
                            );
                        });
                        replacement
                    })
                    .await;
                let latest = match conversation
                    .finish_request(store, compaction, outputs, true)
                    .await
                {
                    Ok(session) => session,
                    Err(reason) => {
                        break self.end(
                            id,
                            ReplyStatus::Failed(format!("工具结果交付失败：{reason}")),
                        );
                    }
                };
                // Output counts cannot reveal accepted users or collaboration messages.
                // Replay from the exact journal boundary persisted with this summary.
                context = replacement;
                context.replay_after_compaction(store, &session, &latest);
                session = latest;
                visible_outputs = session.tool_outputs().len();
                self.update_usage(id, context.measure([]).current);
                tracing::info!(session = %id, %turn, %compaction, channel = ?session.channel, before_tokens = before,
                    after_tokens = after, archived_progress, progress_bytes = instructions.progress.as_ref().map_or(0, String::len), ?restriction, "会话上下文压缩完成");
                self.set_phase(id, ContextPhase::Preparing);
                deliver(ChatEvent::CompactionFinished {
                    session: id,
                    turn,
                    compaction,
                    result: Ok(()),
                });
                if let Some(reason) = restriction {
                    break self.end(id, ReplyStatus::Failed(reason.message().to_owned()));
                }
                if stop.is_cancelled() {
                    break self.stop_and_end(id, &destination, tools).await;
                }
                match tools.receive_collaboration(&destination, turn) {
                    Ok(true) => {
                        let latest = conversation.snapshot();
                        context.replay_after_compaction(store, &session, &latest);
                        session = latest;
                        visible_outputs = session.tool_outputs().len();
                    }
                    Ok(false) => {}
                    Err(reason) => break self.end(id, ReplyStatus::Failed(reason)),
                }
                if gate_final {
                    included_delegations = context.include_delegation_results(&session, turn);
                }
                tools.refresh_memory(&mut context, turn);
                (prepared, declarations) =
                    self.prepare(&session, &mut context, &instructions, tools);
            }
            if stop.is_cancelled() || shutdown.is_cancelled() {
                break self.stop_and_end(id, &destination, tools).await;
            }
            if prepared.usage.projected > capacity.effective {
                tracing::debug!(session = %id, %turn, current_tokens = prepared.usage.current,
                    projected_tokens = prepared.usage.projected, effective_capacity = capacity.effective,
                    "普通请求超过会话模型的有效容量");
                let message = if prepared.messages.is_empty()
                    || prepared.usage.current > capacity.effective
                {
                    "整理后的上下文仍超过模型容量，无法继续本轮。"
                } else {
                    "本批输入超过剩余容量，请分批发送或减少附件。"
                };
                break self.end(id, ReplyStatus::Failed(message.to_owned()));
            }
            let before_admission = Arc::clone(&session);
            if !prepared.messages.is_empty() {
                let count = prepared.messages.len();
                let users = self
                    .take_prepared(id, &prepared)
                    .into_iter()
                    .map(|entry| instructions.append(entry))
                    .collect();
                session = conversation
                    .persist(store, move |conversation, store| {
                        conversation
                            .commit(|session| store.accept_users(session, turn, users))
                            .1
                    })
                    .await;
                let accepted = &session
                    .turns
                    .last()
                    .unwrap_or_else(|| panic!("Session {id} accepted users without a turn"))
                    .messages;
                context.append(&accepted[accepted.len() - count..]);
                awaiting_text_since = awaiting_text_since.or(prepared.submitted_at);
                self.update_usage(
                    id,
                    context
                        .measure_with_task_instructions([], instructions.active_bytes(), 0)
                        .current,
                );
                deliver(ChatEvent::Accepted {
                    session: Arc::clone(&session),
                    messages: prepared.messages,
                    first,
                });
                first = false;
            }
            if stop.is_cancelled() {
                break self.stop_and_end(id, &destination, tools).await;
            }
            let response = MessageId::new_v4();
            self.set_phase(id, ContextPhase::Responding);
            deliver(ChatEvent::ResponseStarted {
                session: id,
                turn,
                response,
            });
            let selected = &session.selection;
            let image_input = client.supports_image_input(&selected.model);
            let developer_message = developer_message(&session);
            let included_outputs = conversation
                .start_request(store, &context, response, true)
                .await;
            let delegations_ready = |session: &Session| {
                session
                    .delegations()
                    .iter()
                    .filter(|task| task.parent_turn == turn)
                    .all(|task| {
                        task.status.is_terminal() && included_delegations.contains(&task.id)
                    })
            };
            let awaiting_answer = session.tool_tasks().values().any(|task| {
                task.origin.turn == turn
                    && task.name == QUESTION_TOOL
                    && task.delivery != RequestDelivery::Succeeded
                    && !included_outputs.contains(&task.origin.task)
            });
            let mut output = ReplyOutput::awaiting_input(awaiting_answer);
            let may_stream_final = !gate_final || (!awaiting_answer && delegations_ready(&session));
            // A turn that inspected the screen may still need to validate a pointing cue.
            let may_speak_early = may_stream_final
                && declarations
                    .items
                    .iter()
                    .any(|tool| tool["type"] == "function" && tool["name"] == SPEAK_TOOL)
                && !session
                    .tool_tasks()
                    .values()
                    .any(|task| task.origin.turn == turn && task.name == COMPUTER_TOOL);
            let mut final_answer_started = false;
            let mut opening = None;
            let mut partial_arguments = String::new();
            let summary_hash = context
                .memory_summary()
                .map(|summary| BuildHasherDefault::<DefaultHasher>::default().hash_one(summary));
            let sent_at = Instant::now();
            let mut saw_text = false;
            let mut previous_visibility = None;
            let mut interrupted = Vec::new();
            let mut appends = 0usize;
            let mut replacements = 0usize;
            let mut progress_bytes = 0usize;
            let mut record_first_text = |text: &str| {
                if !saw_text && !text.is_empty() {
                    saw_text = true;
                    tracing::debug!(session = %id, %response, ?summary_hash,
                        request_to_first_text_ms = sent_at.elapsed().as_millis(),
                        submission_to_first_text_ms = ?awaiting_text_since.take().map(|at| at.elapsed().as_millis()),
                        "已交付普通请求的首段正文");
                }
            };
            let completion = tokio::select! {
                biased;
                () = shutdown.cancelled() => None,
                () = stop.cancelled() => None,
                result = async {
                    tracing::debug!(operation_id, session = %id, %response, turn = session.turns.len(), directory = ?session.directory,
                        channel = ?session.channel, model = selected.model, effort = selected.effort, fast = selected.fast, input_items = context.items().len(),
                        awaiting_answer, ?included_delegations, ?summary_hash, memory_tokens = context.memory_tokens(),
                        "发送会话模型请求");
                    let request = RequestInput {
                        prefix_layout: context.prefix_layout(),
                        previous_tool_layout: previous_tool_layout(&session, context.prefix_layout()),
                        developer_message: &developer_message,
                        task_progress: instructions.progress.as_deref(),
                        tools: &prepared.tools,
                        skill_index: &instructions.skill_index,
                        task_instructions: instructions.blocks(),
                        items: context.items(),
                        memory_summary: context.memory_summary(),
                        tool_output_overrides: Some(context.memory_overrides()),
                    };
                    client.reply(session.channel, selected, &reply_turn, request, &mut output, |progress| {
                        use agentelier_agent_codex_client::ReplyProgress;
                        let mut replace = |messages: Vec<AssistantMessage>, reconnecting| {
                            replacements += 1;
                            progress_bytes += messages.iter().map(|m| m.text.len()).sum::<usize>();
                            deliver(ChatEvent::Progress {
                                session: id, response, update: ReplyUpdate::Replace(messages), reconnecting,
                            });
                        };
                        let (output, appended) = match progress {
                            ReplyProgress::Arguments { output, args } => {
                                const MAX_PREFIX_BYTES: usize = 1024;
                                let call = args.call;
                                if call["name"] == SPEAK_TOOL
                                    && may_speak_early && !final_answer_started
                                    && !stop.is_cancelled() && !shutdown.is_cancelled()
                                    && call["namespace"].as_str().is_none_or(|name| name == "functions")
                                    && call.get("async").is_none_or(|flag| flag == false)
                                    && output.function_calls().count() == 1
                                    && partial_arguments.len() < MAX_PREFIX_BYTES
                                    && let Some(call_id) = call["call_id"].as_str().filter(|id| !id.is_empty())
                                {
                                    let room = MAX_PREFIX_BYTES - partial_arguments.len();
                                    partial_arguments.push_str(&args.delta[..args.delta.floor_char_boundary(room)]);
                                    if args.delta.contains(',')
                                        && !session.tool_tasks().values().any(|task| task.origin.call_id == call_id)
                                        && let Some(lead) = tools.start_opening(&partial_arguments, call_id, &destination, &stop)
                                    {
                                        opening = Some(lead);
                                        args.mark_delivered();
                                        final_answer_started = true;
                                        if !interrupted.is_empty() {
                                            interrupted.clear();
                                            replace(Vec::new(), None);
                                        }
                                        tracing::debug!(session = %id, %response, elapsed_ms = sent_at.elapsed().as_millis(), "发言开场句已交给本机合成");
                                    }
                                }
                                return;
                            }
                            ReplyProgress::Text { output, appended } => (output, appended),
                            ReplyProgress::Reconnecting { output, notice } => {
                                if interrupted.is_empty() {
                                    interrupted = output.messages().filter(|message| {
                                        !message.text.is_empty() && (previous_visibility == Some(true)
                                            || message.phase == Some(AssistantPhase::Commentary))
                                    }).cloned().collect();
                                }
                                replace(interrupted.clone(), Some(notice));
                                return;
                            }
                            ReplyProgress::Restarted => {
                                partial_arguments.clear();
                                previous_visibility = None;
                                final_answer_started = false;
                                replace(interrupted.clone(), None);
                                return;
                            }
                        };
                        let show_final = !gate_final || final_answer_started
                            || (may_stream_final && !output.function_calls().any(|item| T::is_delegation_call(item) || item["name"] == QUESTION_TOOL));
                        let visible = |message: &AssistantMessage| show_final || message.phase == Some(AssistantPhase::Commentary);
                        let same_visibility = previous_visibility.replace(show_final) == Some(show_final);
                        if let Some(delta) = appended
                            && interrupted.is_empty()
                            && same_visibility
                            && output.messages().next_back().is_some_and(visible)
                        {
                            appends += 1;
                            progress_bytes += delta.len();
                            deliver(ChatEvent::Progress {
                                session: id, response, update: ReplyUpdate::Append(delta.to_owned()),
                                reconnecting: None,
                            });
                        } else {
                            let messages: Vec<_> = output.messages().filter(|m|visible(m)).cloned().collect();
                            final_answer_started |= gate_final && messages.iter().any(|message| {
                                !message.text.is_empty() && message.phase != Some(AssistantPhase::Commentary)
                            });
                            if let Some(first) = messages.iter().find(|m|!m.text.is_empty()) {
                                record_first_text(&first.text);
                                interrupted.clear();
                            } else if !interrupted.is_empty() {
                                return;
                            }
                            replace(messages, None);
                        }
                    }).await
                } => Some(result),
            };
            tracing::debug!(%response, appends, replacements, progress_bytes, "已结束回复进度传输");
            let completion = if stop.is_cancelled() || shutdown.is_cancelled() {
                None
            } else {
                completion
            };
            if matches!(completion, Some(Err(ReplyError::ContextLengthExceeded)))
                && !recovering
                && output.is_empty()
                && opening.is_none()
                && !context.checkpoint_items().is_empty()
                && before_admission
                    .turns
                    .iter()
                    .any(|turn| !turn.messages.is_empty())
            {
                deliver(ChatEvent::ResponseRejected {
                    session: id,
                    response,
                });
                if let Err(reason) = conversation
                    .finish_request(store, response, included_outputs, false)
                    .await
                {
                    break self.end(
                        id,
                        ReplyStatus::Failed(format!("工具结果交付失败：{reason}")),
                    );
                }
                tracing::warn!(session = %id, %turn, %response, "服务端拒绝超限请求，将压缩历史后重试一次");
                rejected = Some((before_admission, prepared.usage.pending_user_tokens));
                continue;
            }
            let source = completion
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .map(|completion| completion.source);
            let show_interrupted = !matches!(completion, Some(Ok(_))) && !interrupted.is_empty();
            let (text, messages) = if show_interrupted {
                let text = interrupted
                    .iter()
                    .map(|message| message.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                (text, interrupted)
            } else {
                (output.text(), output.messages().cloned().collect())
            };
            let limited_views = matches!(&completion, Some(Ok(reply)) if reply.limited_views);
            let (mut reply, mut status, end_turn) = match completion {
                Some(Ok(completion)) => {
                    let mut reply = Reply::new(
                        response,
                        text,
                        messages,
                        ResponseResult::Completed(completion.items),
                        completion.usage,
                    );
                    reply.prefix_layout = completion.prefix_layout.map(Arc::from);
                    (reply, ReplyStatus::Completed, completion.end_turn)
                }
                Some(Err(reason)) => (
                    Reply::new(
                        response,
                        text,
                        messages,
                        ResponseResult::Failed(reason.to_string()),
                        None,
                    ),
                    ReplyStatus::Failed(reason.to_string()),
                    None,
                ),
                None => (
                    Reply::stopped(response, text, messages, output.into_indexed_items()),
                    ReplyStatus::Stopped,
                    None,
                ),
            };
            // A limited upload cannot calibrate the full local history on the next request.
            if reply.usage().is_some() && !limited_views {
                reply.set_memory_context_tokens(context.memory_tokens());
                reply.set_tool_declaration_tokens(context.tool_tokens());
                reply.set_task_instruction_tokens(EffectiveContext::task_instruction_tokens(
                    instructions.active_bytes(),
                ));
            }
            let admitted = tools::admit(&session, turn, &reply, &declarations).and_then(|calls| {
                if let Some(lead) = &opening
                    && status == ReplyStatus::Completed
                {
                    let mut speech = calls.iter().filter(|call| call.task.name == SPEAK_TOOL);
                    if speech
                        .next()
                        .is_none_or(|call| call.task.origin.call_id != lead.call_id)
                        || speech.next().is_some()
                    {
                        return Err("发言调用与已经播放的开场不一致。".to_owned());
                    }
                }
                Ok(calls)
            });
            let mut calls = match admitted {
                Ok(calls) => calls,
                Err(reason) => {
                    reply = Reply::new(
                        response,
                        reply.text.clone(),
                        reply.messages().into_owned(),
                        ResponseResult::Failed(reason.clone()),
                        None,
                    );
                    status = ReplyStatus::Failed(reason);
                    Vec::new()
                }
            };
            // A speech proposal must never enter replay, even when the process stops mid-stream.
            // Keep only the tool receipt or the interrupted opening confirmed by the device.
            if let ResponseResult::Completed(items) = &mut reply.result {
                for item in items {
                    if item["type"] == "function_call"
                        && item["name"] == agentelier_agent_context::SPEAK_TOOL
                        && item["namespace"]
                            .as_str()
                            .is_none_or(|namespace| namespace == "functions")
                    {
                        item["arguments"] = serde_json::json!("{}");
                    }
                }
            }
            let closing_speech = match calls.as_slice() {
                [call] if tools.voice_only(call) => Some(call.task.origin.task),
                _ => None,
            };
            let model_continues = closing_speech.is_none()
                && !end_turn.unwrap_or_else(|| {
                    calls.is_empty()
                        || reply.messages().iter().any(|message| {
                            message.phase == Some(AssistantPhase::FinalAnswer)
                                && !message.text.is_empty()
                        })
                });
            let proposes_final = !model_continues
                || reply.messages().iter().any(|message| {
                    !message.text.is_empty() && message.phase != Some(AssistantPhase::Commentary)
                });
            let asking = calls.iter().any(|call| call.task.name == QUESTION_TOOL);
            let needs_answer = (awaiting_answer || asking) && status == ReplyStatus::Completed;
            let defer_final = needs_answer
                || gate_final
                    && !final_answer_started
                    && status == ReplyStatus::Completed
                    && proposes_final
                    && (!delegations_ready(&conversation.snapshot())
                        || reply.context_items().iter().any(T::is_delegation_call));
            if defer_final && closing_speech.is_some() {
                reply.withhold_final_speech();
                calls.clear();
            }
            if gate_final
                && !final_answer_started
                && !show_interrupted
                && (defer_final || status != ReplyStatus::Completed)
            {
                reply.withhold_final_text();
            }
            let request_history: Option<Arc<[serde_json::Value]>> = calls
                .iter()
                .any(|call| tools.captures_history(call))
                .then(|| Arc::from(context.checkpoint_items()));
            let usage = reply.usage();
            let cached_tokens = usage.and_then(|usage| usage.cached_input_tokens);
            tracing::debug!(session = %id, %turn, %response, ?end_turn, ?usage, ?cached_tokens, elapsed_ms = sent_at.elapsed().as_millis(), awaiting_answer, "模型请求已结束");
            tools.record_at_boundary(|closed| {
                if (closed || stop.is_cancelled() || shutdown.is_cancelled())
                    && status != ReplyStatus::Stopped
                {
                    status = ReplyStatus::Stopped;
                    if !final_answer_started {
                        reply.withhold_final_text();
                    }
                    reply.stop_at_boundary();
                    calls.clear();
                }
            });
            if let Some(mut lead) = opening {
                if let Some(call) = calls.iter_mut().find(|call| {
                    call.task.name == SPEAK_TOOL && call.task.origin.call_id == lead.call_id
                }) {
                    call.opening = Some(lead);
                } else {
                    lead.active.cancel();
                    if let Ok(spoken) = lead.played().await
                        && !spoken.is_empty()
                    {
                        reply.record_interrupted_opening(spoken);
                    }
                }
            }
            let tasks = calls.iter().map(|call| call.task.clone()).collect();
            session = conversation
                .persist(store, move |conversation, store| {
                    conversation
                        .commit(|session| {
                            store.record_response_with_tools(session, turn, reply, tasks)
                        })
                        .1
                })
                .await;
            let output_delivery = conversation
                .finish_request(
                    store,
                    response,
                    included_outputs,
                    status == ReplyStatus::Completed,
                )
                .await;
            let reply = session
                .turns
                .last()
                .and_then(|turn| turn.last_reply())
                .unwrap_or_else(|| panic!("Session {id} lost recorded reply {response}"));
            context.record_reply(reply);
            self.update_usage(
                id,
                context
                    .measure_with_task_instructions([], instructions.active_bytes(), 0)
                    .current,
            );
            record_first_text(&reply.text);
            let using_tools = calls
                .iter()
                .any(|call| call.task.name != agentelier_agent_context::SPEAK_TOOL);
            deliver(ChatEvent::ResponseRecorded {
                session: Arc::clone(&session),
                response,
                has_speech: calls
                    .iter()
                    .any(|call| call.task.name == agentelier_agent_context::SPEAK_TOOL),
                using_tools,
            });
            if let Err(reason) = output_delivery {
                break self.end(
                    id,
                    ReplyStatus::Failed(format!("工具结果交付失败：{reason}")),
                );
            }
            // A question is asynchronous, but it does not by itself justify another request.
            let independent_work = calls
                .iter()
                .any(|call| call.task.name != QUESTION_TOOL && call.task.name != SPEAK_TOOL);
            // A mixed batch still runs in full. Do not infer a follow-up from the
            // presence of calls alone when the same batch opened a question.
            let wait_for_input = needs_answer
                && (!independent_work || !model_continues || (asking && end_turn.is_none()));
            let mut synchronous = Vec::new();
            if using_tools {
                self.set_phase(id, ContextPhase::UsingTools);
            }
            let request_tools = Arc::new(declarations);
            for call in calls {
                let asynchronous = call.task.asynchronous;
                let cancel = if call.task.name == QUESTION_TOOL {
                    questions.child_token()
                } else if asynchronous {
                    shutdown.child_token()
                } else {
                    stop.child_token()
                };
                let result = tools.dispatch(
                    call,
                    ToolDestination {
                        turn: destination.clone(),
                        request_tools: Arc::clone(&request_tools),
                        request_history: request_history.clone(),
                        image_input,
                        final_answer_started,
                        source: source.unwrap_or_else(|| {
                            panic!("Admitted tool call has no completed request")
                        }),
                    },
                    cancel,
                );
                if !asynchronous {
                    synchronous.push(result);
                }
            }
            if synchronous.is_empty()
                && independent_work
                && model_continues
                && !defer_final
                && status == ReplyStatus::Completed
            {
                coalesce_async_output(&destination, visible_outputs, &stop, shutdown).await;
            }
            for result in synchronous {
                if let Err(reason) = result
                    .await
                    .unwrap_or_else(|_| panic!("Tool execution dropped its result"))
                {
                    status = ReplyStatus::Failed(reason);
                }
            }
            tokio::task::yield_now().await;
            if using_tools {
                self.set_phase(id, ContextPhase::Preparing);
            }
            if defer_final && status == ReplyStatus::Completed && (!using_tools || wait_for_input) {
                let waiting = Instant::now();
                tracing::debug!(session = %id, %turn, %response, wait_for_input, "暂停模型请求，等待用户或协作结果");
                match wait_for_results(&destination, turn, &stop, tools, wait_for_input).await {
                    Ok(wake) => {
                        tracing::debug!(session = %id, %turn, %response, wake, elapsed_ms = waiting.elapsed().as_millis(), "结束本地等待")
                    }
                    Err(reason) => {
                        tracing::error!(session = %id, %turn, %response, elapsed_ms = waiting.elapsed().as_millis(), "等待协作或工具交付失败");
                        status = ReplyStatus::Failed(reason);
                    }
                }
            }
            // A stale screen rectangle can reject the closing utterance before playback.
            let speech_failed = !defer_final
                && status == ReplyStatus::Completed
                && closing_speech.is_some_and(|task| {
                    conversation.snapshot().tool_tasks()[&task].execution
                        == sessions::TaskExecution::Failed
                });
            match self.boundary(id, status, model_continues || defer_final || speech_failed) {
                TurnBoundary::Continue => {}
                TurnBoundary::Stop => break self.stop_and_end(id, &destination, tools).await,
                TurnBoundary::Finished(ending) => break ending,
            }
        };
        let session = conversation
            .persist(store, move |conversation, store| {
                let (_, session) = conversation
                    .commit(|session| store.end_turn(session, turn, ending.status.clone()));
                tracing::debug!(session = %id, %turn, operation_id, "已交付本轮会话结果");
                deliver(ChatEvent::Finished {
                    operation_id,
                    session: Arc::clone(&session),
                    status: ending.status.clone(),
                    discarded: ending.discarded,
                });
                (session, ending.status)
            })
            .await;
        self.finishing.fetch_sub(1, Ordering::Release);
        Some(session)
    }
}

// A new checkpoint has no reusable request digest. Tool batches at retained
// user boundaries can survive, including a restart before the first reply.
fn previous_tool_layout<'a>(
    session: &'a Session,
    current: Option<&agentelier_agent_models::PrefixLayout>,
) -> Option<&'a agentelier_agent_models::PrefixLayout> {
    if current.is_some() {
        return None;
    }
    session
        .turns
        .iter()
        .rev()
        .flat_map(|turn| turn.messages.iter().rev())
        .find_map(|message| match message {
            agentelier_agent_session_store::HistoryMessage::Assistant(reply)
                if matches!(reply.result, ResponseResult::Completed(_)) =>
            {
                Some(reply.prefix_layout.as_deref())
            }
            _ => None,
        })
        .flatten()
}

async fn compact(
    client: &CodexClient,
    session: &Session,
    developer_message: &str,
    persistent_blocks: &[String],
    tools: &RequestTools,
    history: &mut CompactionHistory<'_>,
) -> Result<Vec<serde_json::Value>, ReplyError> {
    let mut retried = false;
    let turn = agentelier_agent_codex_client::ReplyTurn::new(session.id.to_string());
    loop {
        let request = RequestInput {
            prefix_layout: history.prefix_layout(),
            previous_tool_layout: previous_tool_layout(session, history.prefix_layout()),
            developer_message,
            task_progress: None,
            tools,
            skill_index: &[],
            task_instructions: persistent_blocks,
            items: history.items(),
            memory_summary: None,
            tool_output_overrides: None,
        };
        let result = client
            .compact(&turn, session.channel, &session.selection, request)
            .await;
        if retried || !matches!(result, Err(ReplyError::ContextLengthExceeded)) {
            return result;
        }
        let trimmed = history.trim_delivered_outputs();
        if trimmed == 0 {
            return result;
        }
        tracing::warn!(session = %session.id, trimmed, "压缩请求超限，缩减已交付的工具输出后重试一次");
        retried = true;
    }
}

// A continuation with no new input can resend the entire image history. Give
// fast tools a single shared window without blocking on slower background jobs.
async fn coalesce_async_output(
    destination: &TurnDestination,
    visible_outputs: usize,
    stop: &CancellationToken,
    shutdown: &CancellationToken,
) {
    const WINDOW: Duration = Duration::from_millis(150);
    let mut changes = destination.subscribe();
    let started = Instant::now();
    let deadline = tokio::time::sleep(WINDOW);
    tokio::pin!(deadline);
    let wake = loop {
        {
            let session = destination.snapshot();
            if session.tool_outputs().len() != visible_outputs
                || session.tool_delivery_error().is_some()
            {
                break "output";
            }
        }
        tokio::select! {
            biased;
            () = stop.cancelled() => break "stop",
            () = shutdown.cancelled() => break "shutdown",
            () = destination.wait_for_user() => break "user",
            () = &mut deadline => break "timeout",
            update = changes.changed() => {
                update.unwrap_or_else(|_| panic!("Tool notifications closed during an active turn"));
            }
        }
    };
    tracing::debug!(
        wake,
        elapsed_ms = started.elapsed().as_millis(),
        "结束异步结果合并窗口"
    );
}

async fn wait_for_results(
    destination: &TurnDestination,
    turn: TurnId,
    stop: &CancellationToken,
    tools: &impl ToolDispatcher,
    wait_for_input: bool,
) -> Result<&'static str, String> {
    let mut changes = destination.subscribe();
    loop {
        if stop.is_cancelled() {
            return Ok("cancelled");
        }
        if let Some(reason) = tools.collaboration_failure() {
            return Err(reason);
        }
        let session = destination.snapshot();
        if let Some(reason) = session.tool_delivery_error() {
            return Err(reason.to_owned());
        }
        let pending = session.tool_tasks().values().any(|task| {
            task.origin.turn == turn && task.name == QUESTION_TOOL && task.result.is_none()
        });
        if wait_for_input && !pending {
            return Ok("answer");
        }
        if !wait_for_input
            && session
                .delegations()
                .iter()
                .filter(|task| task.parent_turn == turn)
                .all(|task| task.status.is_terminal())
        {
            return Ok("delegations_finished");
        }
        if session
            .pending_collaboration(Collaborator::Main)
            .next()
            .is_some()
        {
            return Ok("collaboration");
        }
        tokio::select! {
            biased;
            () = stop.cancelled() => return Ok("cancelled"),
            () = destination.wait_for_user() => return Ok("user_message"),
            update = changes.changed() => {
                update.unwrap_or_else(|_| panic!("Collaboration notifications closed while waiting for results"));
            }
        }
    }
}

struct TurnEnd {
    status: ReplyStatus,
    discarded: Vec<MessageId>,
}

enum TurnBoundary {
    Continue,
    Stop,
    Finished(TurnEnd),
}

impl TurnEnd {
    fn new(runtime: &mut SessionRuntime, status: ReplyStatus) -> Self {
        Self {
            status,
            discarded: runtime.queue.drain(..).map(|entry| entry.user.id).collect(),
        }
    }
}
