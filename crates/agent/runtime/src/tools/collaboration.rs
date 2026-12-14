use super::{Handler, ToolResult, ToolRuntime};
use agentelier_agent_codex_client::CodexClient;
use agentelier_agent_context::{EffectiveContext, MemoryTool};
use agentelier_agent_models::{AssistantPhase, ModelSelection};
use agentelier_agent_session_store::{
    CollaborationContent, CollaborationInput, Collaborator, DelegatedTask, DelegationKind,
    DelegationStatus, MessageId, ReplyStatus, Session, SessionId, TaskExecution, TaskId,
    TaskResources, TurnId, UserMessage,
};
use agentelier_agent_turns::{
    McpToolTarget, QueuedUser, SessionManager, SessionTarget, SpeechOpening, ToolDeclarations,
    ToolDestination, ToolDispatcher, ToolInvocation, TurnDestination,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet, VecDeque},
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

const MAX_AGENTS: usize = 32;
const MAX_ACTIVE_AGENTS: usize = 4;
const DEFAULT_WAIT_SECONDS: u64 = 20;
const MAX_WAIT_SECONDS: u64 = 120;
pub(super) const NAMESPACE: &str = "agentelier_collaboration";

pub(super) fn is_tool(name: &str) -> bool {
    operation(name).is_some()
}

fn operation(name: &str) -> Option<&str> {
    let (namespace, name) = name.split_once('.')?;
    (namespace == NAMESPACE).then_some(name)
}

fn delegates(operation: &str) -> bool {
    matches!(operation, "spawn_agent" | "followup_task")
}

const EXPLICIT_DELEGATION: &str = "Delegate only when the user requests delegation for the current task. Follow any requested division of work and give each child a concrete assignment. Keep edits to shared files in disjoint scopes.";
const ULTRA_DELEGATION: &str = "Actively consider delegating independent work when it will improve speed or quality. Choose a concrete assignment for each child and continue your own work in parallel. Keep edits to shared files in disjoint scopes. The user's explicit instructions about whether and how to delegate take precedence.";

#[derive(Default)]
pub(super) struct Collaborations(Mutex<HashMap<SessionId, Arc<Collaboration>>>);

impl Collaborations {
    fn entries(&self) -> MutexGuard<'_, HashMap<SessionId, Arc<Collaboration>>> {
        self.0
            .lock()
            .unwrap_or_else(|_| panic!("Collaboration registry lock was poisoned"))
    }

    pub(super) fn for_session(
        &self,
        runtime: &Arc<ToolRuntime>,
        session: SessionId,
        client: Arc<CodexClient>,
        shutdown: &CancellationToken,
    ) -> SessionTools {
        let mut entries = self.entries();
        let control = Arc::clone(entries.entry(session).or_insert_with(|| {
            Arc::new(Collaboration {
                session,
                client,
                shutdown: shutdown.clone(),
                state: Mutex::default(),
            })
        }));
        SessionTools {
            runtime: Arc::clone(runtime),
            control,
            child: None,
        }
    }

    pub(super) fn has_work(&self, id: SessionId) -> bool {
        self.entries()
            .get(&id)
            .is_some_and(|control| control.state().is_busy())
    }

    pub(super) fn forget(&self, id: SessionId) {
        self.entries().remove(&id);
    }

    pub(super) fn request_stop(&self, id: SessionId) -> bool {
        let control = self.entries().get(&id).cloned();
        control.is_some_and(|control| {
            let mut state = control.state();
            let working = state.is_busy();
            state.close();
            working
        })
    }

    pub(super) fn reopen(&self, id: SessionId) {
        let control = self.entries().get(&id).cloned();
        if let Some(control) = control {
            let mut state = control.state();
            if !state.is_busy() {
                state.closed = false;
            }
        }
    }

    pub(super) fn add_busy_sessions(&self, sessions: &mut HashSet<SessionId>) {
        for (&id, control) in self.entries().iter() {
            let state = control.state();
            if state.is_busy() {
                sessions.retain(|session| {
                    !state.active.contains_key(session) && !state.unconfirmed.contains_key(session)
                });
                sessions.insert(id);
            }
        }
    }

    pub(super) fn unsaved_errors(&self) -> Vec<String> {
        self.entries()
            .values()
            .flat_map(|control| {
                control
                    .state()
                    .unsaved
                    .values()
                    .map(|result| result.reason.clone())
                    .collect::<Vec<_>>()
            })
            .collect()
    }
}

struct Collaboration {
    session: SessionId,
    client: Arc<CodexClient>,
    shutdown: CancellationToken,
    state: Mutex<CollaborationState>,
}

impl Collaboration {
    fn state(&self) -> MutexGuard<'_, CollaborationState> {
        self.state
            .lock()
            .unwrap_or_else(|_| panic!("Collaboration lock was poisoned"))
    }
}

#[derive(Default)]
struct CollaborationState {
    active: HashMap<SessionId, ActiveDelegation>,
    queued: VecDeque<ScheduledTask>,
    unsaved: HashMap<TaskId, UnsavedResult>,
    unconfirmed: HashMap<SessionId, String>,
    closed: bool,
}

impl CollaborationState {
    fn close(&mut self) {
        self.closed = true;
        for task in self.active.values() {
            task.cancel.cancel();
        }
    }

    fn is_busy(&self) -> bool {
        self.used_slots() != 0 || !self.queued.is_empty() || !self.unsaved.is_empty()
    }

    fn used_slots(&self) -> usize {
        self.active.len() + self.unconfirmed.len()
    }
}

#[derive(Clone)]
struct ActiveDelegation {
    task: TaskId,
    cancel: CancellationToken,
    settled: CancellationToken,
}

struct UnsavedResult {
    agent: SessionId,
    status: DelegationStatus,
    reason: String,
}

struct ScheduledTask {
    task: DelegatedTask,
    parent: TurnDestination,
    authorized: Arc<ChildPermissions>,
    target: SessionTarget,
    history: Option<Vec<Value>>,
}

#[derive(Clone)]
pub(crate) struct SessionTools {
    runtime: Arc<ToolRuntime>,
    control: Arc<Collaboration>,
    child: Option<ChildTools>,
}

#[derive(Clone)]
struct ChildTools {
    agent: SessionId,
    authorized: Arc<ChildPermissions>,
    parent: TurnDestination,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SpawnArguments {
    name: String,
    task: String,
    #[serde(default)]
    inherit_history: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StatusArguments {
    agent_id: Option<SessionId>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SendArguments {
    recipient: String,
    message: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FollowUpArguments {
    agent_id: SessionId,
    name: String,
    task: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InterruptArguments {
    agent_id: SessionId,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WaitArguments {
    timeout_seconds: Option<u64>,
}

impl ToolDispatcher for SessionTools {
    fn declarations(&self, session: &Session) -> ToolDeclarations {
        let model = session.selection.model.as_str();
        let mut tools = self.runtime.declarations(model, session.channel);
        if let Some(child) = &self.child {
            tools
                .items
                .retain(|tool| tool["name"] != agentelier_agent_context::SPEAK_TOOL);
            child.authorized.restrict(&mut tools);
            tracing::debug!(agent=%child.agent, model,
                asynchronous=tools.items.iter().filter(|tool|tool["async"]==true).count(),
                web_search=tools.items.iter().any(|tool|tool["type"]=="web_search"),
                mcp=tools.mcp_targets.len(), "已按子模型与委派权限生成工具声明");
        }
        let mut operations = vec![
            declaration(
                "send_message",
                "Send a message to main or to a child agent ID in this session. An idle agent reads it when it next runs.",
                json!({"recipient": {"type": "string"}, "message": {"type": "string"}}),
                &["recipient", "message"],
            ),
            declaration(
                "wait_for_activity",
                "Wait for a message or saved task result addressed to you. The main assistant also wakes for new user input. A timeout leaves tasks running.",
                json!({"timeout_seconds": {"type": "integer", "minimum": 1, "maximum": MAX_WAIT_SECONDS, "default": DEFAULT_WAIT_SECONDS}}),
                &[],
            ),
        ];
        if self.child.is_none() {
            operations.extend([
                declaration("spawn_agent",
                    "Delegate a concrete independent task. Returns agent and task IDs after admission while the child works in parallel.",
                    json!({
                        "name": {"type": "string"}, "task": {"type": "string"},
                        "inherit_history": {"type": "boolean", "description": "Start with the conversation seen by this request. Defaults to false."}
                    }), &["name", "task"]),
                declaration("agent_status",
                    "Read the names and execution states of tasks for a child agent. Omit agent_id to list tasks in this session.",
                    json!({"agent_id": {"type": "string"}}), &[]),
                declaration("followup_task",
                    "Assign a new task to an existing child in this session. It runs with that child's own history when the previous turn and its tools have finished and a slot is available.",
                    json!({"agent_id": {"type": "string"}, "name": {"type": "string"}, "task": {"type": "string"}}),
                    &["agent_id", "name", "task"]),
                declaration("interrupt_agent",
                    "Cancel the specified child's active turn and pending follow-ups. Waits for the child's tools to finish cleanup.",
                    json!({"agent_id": {"type": "string"}}), &["agent_id"])
            ]);
        }
        tools.items.push(json!({
            "type": "namespace",
            "name": NAMESPACE,
            "description": "Coordinate work within the current chat session.",
            "tools": operations,
        }));
        tools
    }

    fn select_tools<'a>(
        &self,
        session: &Session,
        queued: impl Iterator<Item = &'a str>,
        tools: &mut ToolDeclarations,
    ) {
        super::catalog::select(session, queued, self.child.is_some(), tools);
    }

    fn developer_guidance(&self, selection: &ModelSelection) -> Cow<'static, str> {
        if self.child.is_some() {
            return "You are a child agent in this chat. Work on the assigned task only, within the user's authorization and the scope your parent delegated. Keep shared edits within your assignment. Return findings and any limitations to your parent.".into();
        }
        let delegation = if selection.effort == "ultra" {
            tracing::debug!(session = %self.control.session, "为当前 Ultra 请求附加主动委派指导");
            ULTRA_DELEGATION
        } else {
            EXPLICIT_DELEGATION
        };
        let speech = if self.runtime.voice.is_some() {
            super::speech::GUIDANCE
        } else {
            ""
        };
        format!("{delegation}\n\n{}{speech}", super::memory::GUIDANCE).into()
    }

    fn start_opening(
        &self,
        arguments: &str,
        call_id: &str,
        destination: &TurnDestination,
        cancel: &CancellationToken,
    ) -> Option<SpeechOpening> {
        if self.child.is_some() {
            return None;
        }
        super::speech::start_opening(
            self.runtime.voice.as_ref()?,
            arguments,
            call_id,
            destination,
            cancel,
        )
    }

    fn voice_only(&self, invocation: &ToolInvocation) -> bool {
        super::speech::voice_only(invocation)
    }

    fn captures_history(&self, invocation: &ToolInvocation) -> bool {
        operation(&invocation.task.name) == Some("spawn_agent")
            && serde_json::from_str::<SpawnArguments>(&invocation.arguments)
                .is_ok_and(|arguments| arguments.inherit_history)
    }

    fn refresh_memory(&self, context: &mut EffectiveContext, turn: TurnId) {
        if self.child.is_some() {
            return;
        }
        let (wiki, summary, at) = self.runtime.memory.chat_snapshot();
        context.set_memory(summary, |output| {
            let text = &output.result.text;
            if output.result.execution != TaskExecution::Succeeded {
                return text.clone();
            }
            use agentelier_agent_memory::dialogue;
            match output.tool {
                MemoryTool::Inspect => {
                    dialogue::refresh_inspection(&wiki, text, at, output.turn == turn)
                }
                MemoryTool::Change => dialogue::change_receipt(text),
            }
        });
    }

    fn gates_final_answer(&self) -> bool {
        self.child.is_none()
    }

    fn is_delegation_call(item: &Value) -> bool {
        item["type"] == "function_call"
            && item["namespace"] == NAMESPACE
            && item["name"].as_str().is_some_and(delegates)
    }

    fn collaboration_failure(&self) -> Option<String> {
        self.control
            .state()
            .unsaved
            .values()
            .next()
            .map(|result| result.reason.clone())
    }

    fn record_at_boundary<R>(&self, record: impl FnOnce(bool) -> R) -> R {
        if self.child.is_some() {
            return record(false);
        }
        let state = self.control.state();
        record(state.closed)
    }

    async fn finish_stopping(&self, destination: &TurnDestination) -> Result<(), String> {
        if self.child.is_some() {
            return Ok(());
        }
        let active: Vec<_> = {
            let mut state = self.control.state();
            state.close();
            self.start_waiting(&mut state);
            state
                .active
                .values()
                .map(|job| job.settled.clone())
                .collect()
        };
        let mut errors: Vec<_> = self
            .runtime
            .finish_session_tools(self.control.session)
            .await
            .err()
            .into_iter()
            .collect();
        for settled in active {
            settled.cancelled().await;
        }
        let mut state = self.control.state();
        errors.extend(self.retry_results(&mut state, destination).err());
        errors.extend(state.unconfirmed.values().cloned());
        if errors.is_empty() {
            Ok(())
        } else {
            Err(format!("无法确认会话停止：{}", errors.join("；")))
        }
    }

    fn receive_collaboration(
        &self,
        destination: &TurnDestination,
        turn: TurnId,
    ) -> Result<bool, String> {
        let mut state = self.control.state();
        let recipient = self.identity();
        let parent = self.parent(destination);
        if recipient == Collaborator::Main {
            self.retry_results(&mut state, parent)?;
            self.recover_delegations(&state, parent)?;
            self.start_waiting(&mut state);
        }
        let inputs: Vec<_> = parent
            .snapshot()
            .pending_collaboration(recipient)
            .cloned()
            .collect();
        if inputs.is_empty() {
            return Ok(false);
        }
        let appended = destination
            .commit(|store, session| store.accept_collaboration(session, turn, &inputs))
            .map_err(|error| format!("无法保存协作输入：{error}"))?;
        let ids = inputs.into_iter().map(|input| input.id).collect();
        parent
            .commit(|store, session| store.mark_collaboration_delivered(session, recipient, ids))
            .map_err(|error| format!("无法确认协作输入交付：{error}"))?;
        Ok(appended)
    }

    fn dispatch(
        &self,
        invocation: ToolInvocation,
        destination: ToolDestination,
        cancel: CancellationToken,
    ) -> oneshot::Receiver<Result<(), String>> {
        let handler: Option<Arc<Handler>> = if is_tool(&invocation.task.name) {
            let tools = self.clone();
            Some(Arc::new(move |call, cancel, destination| {
                let tools = tools.clone();
                Box::pin(async move {
                    let operation = operation(&call.task.name)
                        .unwrap_or_else(|| panic!("Invalid collaboration tool {}", call.task.name));
                    let result = match operation {
                        operation if destination.final_answer_started() && delegates(operation) => {
                            Err("本次响应已开始向用户交付最终答复，无法接纳新的委派。".to_owned())
                        }
                        "spawn_agent" => tools.spawn(&call, &cancel, destination),
                        "agent_status" => tools.status(&call, &destination),
                        "send_message" => tools.send(&call, &cancel, &destination),
                        "followup_task" => tools.follow_up(&call, &cancel, &destination),
                        "wait_for_activity" => tools.wait(&call, &cancel, &destination).await,
                        "interrupt_agent" => tools.interrupt(&call, &cancel, &destination).await,
                        _ => panic!("Unknown collaboration tool {}", call.task.name),
                    };
                    tool_result(result)
                })
            }))
        } else {
            None
        };
        self.runtime
            .dispatch(invocation, destination, cancel, handler)
    }
}

impl SessionTools {
    async fn interrupt(
        &self,
        call: &ToolInvocation,
        cancel: &CancellationToken,
        destination: &ToolDestination,
    ) -> Result<Value, String> {
        let source = self.main_source(call, destination)?;
        let arguments: InterruptArguments = serde_json::from_str(&call.arguments)
            .map_err(|error| format!("中断子 Agent 的参数无效：{error}"))?;
        let agent = arguments.agent_id;
        if !source.knows_collaborator(Collaborator::Child(agent)) {
            return Err(format!("当前会话找不到子 Agent {agent}。"));
        }
        let (active, queued) = {
            let mut state = self.control.state();
            let active = state.active.get(&agent).cloned();
            if let Some(active) = &active {
                active.cancel.cancel();
            }
            let queued = self.cancel_queued(
                &mut state,
                Some(agent),
                "主助手中断了此子 Agent，追加任务未启动。",
            );
            (active, queued)
        };
        if let Some(active) = &active {
            tokio::select! {
                biased;
                () = cancel.cancelled() => return Err("主助手已停止等待中断确认。".to_owned()),
                () = active.settled.cancelled() => {}
            }
        }
        let state = self.control.state();
        if let Some(reason) = state.unconfirmed.get(&agent) {
            return Err(reason.clone());
        }
        if let Some(result) = state.unsaved.values().find(|result| result.agent == agent) {
            return Err(result.reason.clone());
        }
        Ok(
            json!({"agent_id": agent, "active_task": active.map(|active| active.task), "cancelled_queue": queued}),
        )
    }

    async fn wait(
        &self,
        call: &ToolInvocation,
        cancel: &CancellationToken,
        destination: &ToolDestination,
    ) -> Result<Value, String> {
        let recipient = self.validate_source(call, destination)?;
        let arguments: WaitArguments = serde_json::from_str(&call.arguments)
            .map_err(|error| format!("协作等待参数无效：{error}"))?;
        let seconds = arguments.timeout_seconds.unwrap_or(DEFAULT_WAIT_SECONDS);
        if !(1..=MAX_WAIT_SECONDS).contains(&seconds) {
            return Err(format!("等待时间必须在 1 到 {MAX_WAIT_SECONDS} 秒之间。"));
        }
        let parent = self.parent(destination);
        let mut changes = parent.subscribe();
        let incoming = async {
            loop {
                if parent
                    .snapshot()
                    .pending_collaboration(recipient)
                    .next()
                    .is_some()
                {
                    return;
                }
                changes
                    .changed()
                    .await
                    .unwrap_or_else(|_| panic!("Collaboration notifications closed during a turn"));
            }
        };
        let wake = tokio::select! {
            biased;
            () = cancel.cancelled() => "cancelled",
            () = destination.wait_for_user(), if recipient == Collaborator::Main => "user_input",
            () = incoming => "activity",
            () = tokio::time::sleep(Duration::from_secs(seconds)) => "timed_out",
        };
        Ok(json!({"status": wake}))
    }

    fn identity(&self) -> Collaborator {
        self.child
            .as_ref()
            .map_or(Collaborator::Main, |child| Collaborator::Child(child.agent))
    }

    fn parent<'a>(&'a self, destination: &'a TurnDestination) -> &'a TurnDestination {
        self.child
            .as_ref()
            .map_or(destination, |child| &child.parent)
    }

    fn validate_source(
        &self,
        call: &ToolInvocation,
        destination: &TurnDestination,
    ) -> Result<Collaborator, String> {
        let actor = self.identity();
        let session = match actor {
            Collaborator::Main => self.control.session,
            Collaborator::Child(agent) => agent,
        };
        if call.task.origin.session != session || destination.snapshot().id != session {
            return Err("协作工具的调用来源与当前会话身份不匹配。".to_owned());
        }
        Ok(actor)
    }

    fn send(
        &self,
        call: &ToolInvocation,
        cancel: &CancellationToken,
        destination: &ToolDestination,
    ) -> Result<Value, String> {
        let sender = self.validate_source(call, destination)?;
        let arguments: SendArguments = serde_json::from_str(&call.arguments)
            .map_err(|error| format!("协作消息参数无效：{error}"))?;
        let recipient = match arguments.recipient.as_str() {
            "main" => Collaborator::Main,
            id => Collaborator::Child(
                id.parse()
                    .map_err(|_| format!("无法识别协作接收者 {id}。"))?,
            ),
        };
        let text = arguments.message.trim();
        if recipient == sender || text.is_empty() {
            return Err("请指定其他 Agent 为接收者，并提供消息内容。".to_owned());
        }
        let state = self.control.state();
        if state.closed || self.control.shutdown.is_cancelled() || cancel.is_cancelled() {
            return Err("会话已停止接纳协作消息。".to_owned());
        }
        let parent = self.parent(destination);
        if !parent.snapshot().knows_collaborator(recipient) {
            return Err(format!(
                "当前会话找不到协作接收者 {}。",
                arguments.recipient
            ));
        }
        let id = MessageId::new_v4();
        parent
            .commit(|store, session| {
                store.send_collaboration(
                    session,
                    CollaborationInput {
                        id,
                        sender,
                        recipient,
                        content: CollaborationContent::Message {
                            text: text.to_owned(),
                        },
                    },
                )
            })
            .map_err(|error| format!("无法保存协作消息：{error}"))?;
        Ok(json!({"message_id": id}))
    }

    fn status(
        &self,
        call: &ToolInvocation,
        destination: &ToolDestination,
    ) -> Result<Value, String> {
        let source = self.main_source(call, destination)?;
        let arguments: StatusArguments = serde_json::from_str(&call.arguments)
            .map_err(|error| format!("查询子任务的参数无效：{error}"))?;
        let tasks: Vec<_> = source
            .delegations()
            .iter()
            .filter(|task| arguments.agent_id.is_none_or(|id| task.agent == id))
            .map(|task| {
                json!({
                    "agent_id": task.agent, "task_id": task.id, "name": task.name,
                    "parent_turn": task.parent_turn, "status": task.status.name(),
                })
            })
            .collect();
        if tasks.is_empty()
            && let Some(id) = arguments.agent_id
        {
            return Err(format!("当前会话找不到子 Agent {id}。"));
        }
        Ok(json!({"tasks": tasks}))
    }

    fn main_source(
        &self,
        call: &ToolInvocation,
        destination: &ToolDestination,
    ) -> Result<Arc<Session>, String> {
        if self.validate_source(call, destination)? != Collaborator::Main {
            return Err("此协作操作仅限当前会话的主助手。".to_owned());
        }
        Ok(destination.snapshot())
    }

    fn spawn(
        &self,
        call: &ToolInvocation,
        cancel: &CancellationToken,
        destination: ToolDestination,
    ) -> Result<Value, String> {
        let origin = &call.task.origin;
        self.main_source(call, &destination)?;
        let arguments: SpawnArguments = serde_json::from_str(&call.arguments)
            .map_err(|error| format!("创建子 Agent 的参数无效：{error}"))?;
        let name = arguments.name.trim();
        let instructions = arguments.task.trim();
        if name.is_empty() || instructions.is_empty() {
            return Err("子任务的名称和内容不能为空。".to_owned());
        }
        let history = arguments
            .inherit_history
            .then(|| replayable_history(destination.request_history()))
            .transpose()?;
        let mut state = self.control.state();
        if state.closed || self.control.shutdown.is_cancelled() || cancel.is_cancelled() {
            return Err("会话已停止接纳子任务。".to_owned());
        }
        let source = destination.snapshot();
        if source
            .delegations()
            .iter()
            .filter(|task| task.kind == DelegationKind::Initial)
            .count()
            >= MAX_AGENTS
        {
            return Err(format!(
                "会话已达到累计创建上限（{MAX_AGENTS} 个子 Agent）。"
            ));
        }
        if state.used_slots() >= MAX_ACTIVE_AGENTS {
            return Err(format!(
                "会话已达到并发执行上限（{MAX_ACTIVE_AGENTS} 个子 Agent）。"
            ));
        }
        let agent = SessionId::new_v4();
        let mut task = DelegatedTask {
            id: TaskId::new_v4(),
            agent,
            parent_turn: origin.turn,
            name: name.to_owned(),
            instructions: instructions.to_owned(),
            kind: DelegationKind::Initial,
            status: DelegationStatus::Running,
            selection: None,
        };
        let child = destination
            .commit(|store, session| {
                store.register_subagent(session, &mut task, |parent| {
                    self.control.client.delegated_selection(parent)
                })
            })
            .map_err(|error| format!("无法登记子 Agent：{error}"))?;
        let accepted = json!({"agent_id": agent, "task_id": task.id});
        self.launch(
            &mut state,
            ScheduledTask {
                task,
                parent: destination.turn_destination(),
                authorized: child_tools(&destination),
                target: SessionTarget::New(Arc::new(child)),
                history,
            },
        );
        Ok(accepted)
    }

    fn follow_up(
        &self,
        call: &ToolInvocation,
        cancel: &CancellationToken,
        destination: &ToolDestination,
    ) -> Result<Value, String> {
        self.main_source(call, destination)?;
        let arguments: FollowUpArguments = serde_json::from_str(&call.arguments)
            .map_err(|error| format!("追加子任务的参数无效：{error}"))?;
        let name = arguments.name.trim();
        let instructions = arguments.task.trim();
        if name.is_empty() || instructions.is_empty() {
            return Err("子任务的名称和内容不能为空。".to_owned());
        }
        let mut state = self.control.state();
        if state.closed || self.control.shutdown.is_cancelled() || cancel.is_cancelled() {
            return Err("会话已停止接纳子任务。".to_owned());
        }
        let agent = arguments.agent_id;
        if !destination
            .snapshot()
            .knows_collaborator(Collaborator::Child(agent))
        {
            return Err(format!("当前会话找不到子 Agent {agent}。"));
        }
        if let Some(reason) = state.unconfirmed.get(&agent) {
            return Err(reason.clone());
        }
        if state
            .active
            .get(&agent)
            .is_some_and(|active| active.cancel.is_cancelled())
        {
            return Err(format!("子 Agent {agent} 正在停止，暂时不能接纳追加任务。"));
        }
        let task = DelegatedTask {
            id: TaskId::new_v4(),
            agent,
            parent_turn: call.task.origin.turn,
            name: name.to_owned(),
            instructions: instructions.to_owned(),
            kind: DelegationKind::FollowUp,
            status: DelegationStatus::Queued,
            selection: None,
        };
        destination
            .commit(|store, session| store.register_delegation(session, task.clone()))
            .map_err(|error| format!("无法登记追加子任务：{error}"))?;
        let accepted = json!({"agent_id": agent, "task_id": task.id});
        state.queued.push_back(ScheduledTask {
            task,
            parent: destination.turn_destination(),
            authorized: child_tools(destination),
            target: SessionTarget::Existing(agent),
            history: None,
        });
        self.start_waiting(&mut state);
        Ok(accepted)
    }

    fn start_waiting(&self, state: &mut CollaborationState) {
        if self.control.shutdown.is_cancelled() || state.closed {
            drop(self.cancel_queued(state, None, "会话已停止，追加任务未启动。"));
            return;
        }
        if state.unconfirmed.len() >= MAX_ACTIVE_AGENTS {
            drop(self.cancel_queued(
                state,
                None,
                "子 Agent 执行名额均有未确认的工具收尾，追加任务未启动。",
            ));
            return;
        }
        while state.used_slots() < MAX_ACTIVE_AGENTS {
            let Some(index) = state.queued.iter().position(|job| {
                !state.active.contains_key(&job.task.agent)
                    && !state.unconfirmed.contains_key(&job.task.agent)
                    && !state
                        .unsaved
                        .values()
                        .any(|result| result.agent == job.task.agent)
            }) else {
                break;
            };
            let job = state
                .queued
                .remove(index)
                .unwrap_or_else(|| panic!("Queued delegation disappeared"));
            let result = job
                .parent
                .commit(|store, session| store.start_delegation(session, job.task.id));
            agentelier_agent_session_store::expect_execution(
                self.control.session,
                "delegation_started",
                result,
            );
            self.launch(state, job);
        }
    }

    fn cancel_queued(
        &self,
        state: &mut CollaborationState,
        target: Option<SessionId>,
        reason: &str,
    ) -> Vec<TaskId> {
        let mut cancelled = Vec::new();
        let mut queue = std::mem::take(&mut state.queued);
        while let Some(job) = queue.pop_front() {
            if target.is_none_or(|target| target == job.task.agent) {
                cancelled.push(job.task.id);
                let status = DelegationStatus::Interrupted(reason.to_owned());
                self.finish_task(state, &job.parent, &job.task, status);
            } else {
                state.queued.push_back(job);
            }
        }
        cancelled
    }

    fn retry_results(
        &self,
        state: &mut CollaborationState,
        parent: &TurnDestination,
    ) -> Result<(), String> {
        let mut failure = None;
        state.unsaved.retain(
            |&task, result| match save_result(parent, task, &result.status) {
                Ok(()) => false,
                Err(reason) => {
                    result.reason = reason;
                    failure = Some(result.reason.clone());
                    true
                }
            },
        );
        failure.map_or(Ok(()), Err)
    }

    fn finish_task(
        &self,
        state: &mut CollaborationState,
        parent: &TurnDestination,
        task: &DelegatedTask,
        status: DelegationStatus,
    ) {
        match save_result(parent, task.id, &status) {
            Ok(()) => {
                tracing::debug!(session = %self.control.session, agent = %task.agent, task = %task.id, "子任务已保存终态");
            }
            Err(reason) => {
                tracing::error!(session = %self.control.session, task = %task.id, %reason, "子任务结果写入失败");
                state.unsaved.insert(
                    task.id,
                    UnsavedResult {
                        agent: task.agent,
                        status,
                        reason,
                    },
                );
            }
        }
    }

    fn recover_delegations(
        &self,
        state: &CollaborationState,
        parent: &TurnDestination,
    ) -> Result<(), String> {
        for task in parent
            .snapshot()
            .delegations()
            .iter()
            .filter(|task| !task.status.is_terminal())
        {
            if state
                .active
                .get(&task.agent)
                .is_some_and(|active| active.task == task.id)
                || state.queued.iter().any(|queued| queued.task.id == task.id)
            {
                continue;
            }
            let status =
                DelegationStatus::Interrupted("上次应用运行中断，子任务没有完成。".to_owned());
            parent
                .commit(|store, session| store.finish_delegation(session, task.id, status))
                .map_err(|error| format!("无法保存恢复后的子任务状态：{error}"))?;
        }
        Ok(())
    }

    fn launch(&self, state: &mut CollaborationState, job: ScheduledTask) {
        let agent = job.task.agent;
        let active = ActiveDelegation {
            task: job.task.id,
            cancel: self.control.shutdown.child_token(),
            settled: CancellationToken::new(),
        };
        assert!(
            state.active.insert(agent, active.clone()).is_none(),
            "Duplicate active delegated agent {agent}"
        );
        let tools = Self {
            runtime: Arc::clone(&self.runtime),
            control: Arc::clone(&self.control),
            child: Some(ChildTools {
                agent,
                authorized: Arc::clone(&job.authorized),
                parent: job.parent.clone(),
            }),
        };
        self.runtime.spawn_delegated(async move {
            tools.run_child(job, active).await;
        });
    }

    async fn run_child(&self, job: ScheduledTask, active: ActiveDelegation) {
        let ScheduledTask {
            parent,
            task,
            mut target,
            history,
            ..
        } = job;
        let child = self
            .child
            .as_ref()
            .unwrap_or_else(|| panic!("Delegated turn has no child identity"));
        let store = Arc::new(parent.delegated_histories());
        if matches!(target, SessionTarget::Existing(_))
            && !agentelier_agent_session_store::expect_execution(
                child.agent,
                "delegated_history_exists",
                store.contains(child.agent),
            )
        {
            target = SessionTarget::New(Arc::new(parent.snapshot().restore_delegated(child.agent)));
        }
        let user = QueuedUser::new(
            UserMessage {
                microphone_wav: None,
                id: MessageId::new_v4(),
                screenshots: Vec::new(),
                text: format!("Delegated task: {}\n\n{}", task.name, task.instructions),
            },
            Vec::new(),
            Vec::new(),
        );
        tracing::debug!(session = %self.control.session, agent = %child.agent, task = %task.id, channel = ?parent.snapshot().channel, "开始执行子任务");
        let outcome = SessionManager::run_delegated(
            &self.control.client,
            &store,
            target,
            &active.cancel,
            self,
            user,
            history,
        )
        .await;
        let cleanup = self.runtime.finish_delegated(child.agent).await;
        let mut state = self.control.state();
        let status = match cleanup {
            Err(reason) => {
                let reason = format!("无法确认子 Agent {} 的工具收尾：{reason}", child.agent);
                state.unconfirmed.insert(child.agent, reason.clone());
                drop(self.cancel_queued(&mut state, Some(child.agent), &reason));
                DelegationStatus::Failed(reason)
            }
            Ok(()) if active.cancel.is_cancelled() => {
                DelegationStatus::Interrupted("子轮次已取消并完成收尾。".to_owned())
            }
            Ok(()) => match outcome {
                Some((session, ReplyStatus::Completed)) => {
                    let reply = session
                        .turns
                        .last()
                        .and_then(|turn| turn.last_reply())
                        .unwrap_or_else(|| {
                            panic!("Completed delegated task {} has no reply", task.id)
                        });
                    let messages = reply.messages();
                    let final_text = messages
                        .iter()
                        .filter(|message| message.phase == Some(AssistantPhase::FinalAnswer))
                        .map(|message| message.text.as_str())
                        .collect::<Vec<_>>()
                        .join("\n");
                    DelegationStatus::Completed(if final_text.is_empty() {
                        reply.text.clone()
                    } else {
                        final_text
                    })
                }
                Some((_, ReplyStatus::Failed(reason))) => DelegationStatus::Failed(reason),
                Some((_, ReplyStatus::Stopped | ReplyStatus::Interrupted)) | None => {
                    DelegationStatus::Interrupted("子轮次已取消。".to_owned())
                }
                Some((_, ReplyStatus::Pending)) => {
                    panic!("Delegated task {} returned pending", task.id)
                }
            },
        };
        self.finish_task(&mut state, &parent, &task, status);
        assert!(
            state
                .active
                .remove(&child.agent)
                .is_some_and(|entry| entry.task == task.id),
            "Delegated agent {} lost its slot",
            child.agent
        );
        active.settled.cancel();
        self.start_waiting(&mut state);
        if state.closed
            && state.active.is_empty()
            && !parent
                .snapshot()
                .turns
                .last()
                .is_some_and(|turn| turn.status == ReplyStatus::Pending)
        {
            let mut errors: Vec<_> = state.unconfirmed.values().cloned().collect();
            errors.extend(self.retry_results(&mut state, &parent).err());
            if !errors.is_empty() {
                parent.report_background_stop_failure(format!(
                    "无法确认会话停止：{}",
                    errors.join("；")
                ));
            }
        }
    }
}

fn save_result(
    parent: &TurnDestination,
    task: TaskId,
    status: &DelegationStatus,
) -> Result<(), String> {
    let save =
        || parent.commit(|store, session| store.finish_delegation(session, task, status.clone()));
    save()
        .or_else(|_| save())
        .map_err(|error| format!("无法保存子任务 {task} 的结果：{error}"))
}

struct ChildPermissions {
    functions: HashSet<String>,
    clock: HashSet<String>,
    web_search: bool,
    mcp: HashMap<String, McpToolTarget>,
}

impl ChildPermissions {
    fn restrict(&self, tools: &mut ToolDeclarations) {
        tools.items.retain_mut(|tool| {
            let name = tool["name"].as_str().unwrap_or_default();
            match tool["type"].as_str() {
                Some("web_search") => self.web_search,
                Some("namespace") if name == "clock" => {
                    let clock = tool["tools"]
                        .as_array_mut()
                        .unwrap_or_else(|| panic!("Clock namespace has no members"));
                    clock.retain(|member| {
                        member["name"]
                            .as_str()
                            .is_some_and(|name| self.clock.contains(name))
                    });
                    !clock.is_empty()
                }
                Some("function") => match tools.mcp_targets.get(name) {
                    Some(target) => self.mcp.get(name) == Some(target),
                    None => self.functions.contains(name),
                },
                _ => false,
            }
        });
        tools
            .mcp_targets
            .retain(|name, target| self.mcp.get(name) == Some(target));
    }
}

fn child_tools(destination: &ToolDestination) -> Arc<ChildPermissions> {
    let parent = destination.request_tools();
    let mut functions: HashSet<_> = parent
        .deferred
        .iter()
        .filter(|name| !super::memory::is_tool(name) && name.as_str() != NAMESPACE)
        .cloned()
        .collect();
    let mut clock = HashSet::new();
    let mut web_search = false;
    for tool in &parent.items {
        match tool["type"].as_str() {
            Some("web_search") => web_search = true,
            Some("namespace") if tool["name"] == "clock" => {
                for item in tool["tools"]
                    .as_array()
                    .unwrap_or_else(|| panic!("Clock namespace has no members"))
                {
                    if let Some(name) = item["name"].as_str() {
                        clock.insert(name.to_owned());
                    }
                }
            }
            Some("function") => {
                if let Some(name) = tool["name"].as_str()
                    && !super::memory::is_tool(name)
                    && !parent.mcp_targets.contains_key(name)
                {
                    functions.insert(name.to_owned());
                }
            }
            _ => {}
        }
    }
    Arc::new(ChildPermissions {
        functions,
        clock,
        web_search,
        mcp: parent.mcp_targets.clone(),
    })
}

fn replayable_history(history: Option<&[Value]>) -> Result<Vec<Value>, String> {
    let history = history.ok_or("这次委派请求没有可重放的历史快照。")?;
    let mut pending = HashSet::new();
    for item in history {
        match item["type"].as_str() {
            Some("function_call")
                if item["call_id"]
                    .as_str()
                    .is_some_and(|id| pending.insert(id)) => {}
            Some("function_call_output")
                if item["call_id"]
                    .as_str()
                    .is_some_and(|id| pending.remove(id)) => {}
            Some("function_call" | "function_call_output" | "item_reference") | None => {
                return Err("委派请求包含无法重放的工具调用或历史引用。".to_owned());
            }
            Some(_) => {}
        }
    }
    if !pending.is_empty() {
        return Err("委派请求历史仍有未交付结果的工具调用。".to_owned());
    }
    Ok(history.to_vec())
}

fn tool_result(result: Result<Value, String>) -> ToolResult {
    let (execution, text) = match result {
        Ok(value) => (TaskExecution::Succeeded, value.to_string()),
        Err(reason) => (TaskExecution::Failed, reason),
    };
    ToolResult {
        execution,
        text,
        resources: TaskResources::None,
        attachments: Vec::new(),
    }
}

fn declaration(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "function", "name": name, "description": description,
        "parameters": {"type": "object", "properties": properties, "required": required, "additionalProperties": false}
    })
}
