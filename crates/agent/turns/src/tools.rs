use crate::{ChatEvent, Conversation};
use agentelier_agent_codex_client::RequestSource;
use agentelier_agent_context::EffectiveContext;
use agentelier_agent_models::ModelSelection;
use agentelier_agent_session_store::{
    Artifact, ExecutionId, Reply, ReplyArtifact, ReplyArtifactDefinition, ResponseResult, Session,
    SessionId, SessionStore, SliderArtifact, SliderDefinition, TaskId, TaskOrigin, ToolCompletion,
    ToolTask, TurnId,
};
use serde_json::Value;
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    future::Future,
    io,
    ops::Deref,
    sync::Arc,
};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub struct ToolInvocation {
    pub task: ToolTask,
    pub task_intent: Option<String>,
    pub arguments: String,
    pub mcp_target: Option<McpToolTarget>,
    pub opening: Option<SpeechOpening>,
}

pub struct SpeechOpening {
    pub call_id: String,
    pub text: String,
    pub active: CancellationToken,
    pub playback: tokio::task::JoinHandle<Result<String, &'static str>>,
}

impl SpeechOpening {
    pub async fn played(&mut self) -> Result<String, &'static str> {
        (&mut self.playback)
            .await
            .unwrap_or_else(|error| panic!("Speech opening worker failed: {error}"))
    }
}

impl Drop for SpeechOpening {
    fn drop(&mut self) {
        self.active.cancel();
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct McpToolTarget {
    pub server_id: Uuid,
    pub generation: Uuid,
    pub operation: McpOperation,
}

#[derive(Clone, PartialEq, Eq)]
pub enum McpOperation {
    Direct(String),
    Search,
    Invoke,
}

#[derive(Clone)]
pub struct ToolDeclarations {
    pub items: Vec<Value>,
    pub deferred: HashSet<String>,
    pub mcp_targets: HashMap<String, McpToolTarget>,
}

#[derive(Clone)]
pub struct ToolDestination {
    pub(crate) turn: TurnDestination,
    pub(crate) request_tools: Arc<ToolDeclarations>,
    pub(crate) request_history: Option<Arc<[Value]>>,
    pub(crate) image_input: bool,
    pub(crate) source: RequestSource,
    pub(crate) final_answer_started: bool,
}

#[derive(Clone)]
pub struct TurnDestination {
    pub(crate) conversation: Arc<Conversation>,
    pub(crate) store: Arc<SessionStore>,
    pub(crate) deliver: Arc<dyn Fn(ChatEvent) + Send + Sync>,
    pub(crate) queued_users: tokio::sync::watch::Receiver<bool>,
}

impl Deref for ToolDestination {
    type Target = TurnDestination;

    fn deref(&self) -> &Self::Target {
        &self.turn
    }
}

impl TurnDestination {
    pub fn open_artifact(
        &self,
        id: agentelier_agent_session_store::ArtifactId,
    ) -> io::Result<std::fs::File> {
        self.store.open_artifact(self.snapshot().id, id)
    }

    pub fn speech_progress(&self, session: SessionId, call_id: &str, text: String) {
        (self.deliver)(ChatEvent::SpeechProgress {
            session,
            call_id: call_id.to_owned(),
            text,
        });
    }
}

impl ToolDestination {
    pub fn source(&self) -> RequestSource {
        self.source
    }

    pub fn supports_image_input(&self) -> bool {
        self.image_input
    }

    pub fn final_answer_started(&self) -> bool {
        self.final_answer_started
    }

    pub fn turn_destination(&self) -> TurnDestination {
        self.turn.clone()
    }

    pub fn request_tools(&self) -> &ToolDeclarations {
        &self.request_tools
    }

    pub fn request_history(&self) -> Option<&[Value]> {
        self.request_history.as_deref()
    }
}

impl TurnDestination {
    pub fn publish_reply_artifact(
        &self,
        origin: TaskOrigin,
        definition: ReplyArtifactDefinition,
        resolved_skill_script: Option<String>,
    ) -> io::Result<ReplyArtifact> {
        self.commit(|store, session| {
            store.publish_reply_artifact(session, origin, definition, resolved_skill_script)
        })
    }

    pub fn publish_slider(
        &self,
        origin: TaskOrigin,
        definition: SliderDefinition,
        source: &str,
    ) -> io::Result<(SliderArtifact, String)> {
        self.commit(|store, session| store.publish_slider(session, origin, definition, source))
    }

    pub fn submit_artifact(
        &self,
        origin: TaskOrigin,
        name: Option<String>,
        bytes: Vec<u8>,
        sticker: bool,
    ) -> io::Result<Artifact> {
        assert_eq!(
            origin.session,
            self.snapshot().id,
            "Artifact task belongs to another conversation"
        );
        let artifact = self.store.submit_artifact(origin, name, bytes, sticker)?;
        self.commit(|_, session| session.record_artifact(artifact.clone()));
        Ok(artifact)
    }

    pub fn report_background_stop_failure(&self, reason: String) {
        (self.deliver)(ChatEvent::BackgroundStopUnconfirmed {
            session: self.snapshot().id,
            reason,
        });
    }

    pub async fn wait_for_user(&self) {
        let mut queued_users = self.queued_users.clone();
        drop(
            queued_users
                .wait_for(|queued| *queued)
                .await
                .unwrap_or_else(|_| panic!("User input queue closed during an active turn")),
        );
    }

    pub fn commit<R>(&self, update: impl FnOnce(&SessionStore, &mut Session) -> R) -> R {
        self.conversation
            .commit(|session| update(&self.store, session))
            .0
    }

    pub fn delegated_histories(&self) -> SessionStore {
        self.store.delegated_histories(self.snapshot().id)
    }

    pub async fn cancelling(&self, origin: &TaskOrigin) -> io::Result<()> {
        let origin = origin.clone();
        self.conversation
            .persist(&self.store, move |conversation, store| {
                conversation
                    .commit(|session| store.cancel_tool_execution(session, &origin))
                    .0
            })
            .await
    }

    pub fn snapshot(&self) -> Arc<Session> {
        self.conversation.snapshot()
    }

    pub fn subscribe(&self) -> tokio::sync::watch::Receiver<()> {
        self.conversation.subscribe()
    }

    pub async fn process_exit(
        &self,
        origin: &TaskOrigin,
        exit: agentelier_agent_session_store::ProcessExit,
    ) -> io::Result<()> {
        let origin = origin.clone();
        let deliver = Arc::clone(&self.deliver);
        self.conversation
            .persist(&self.store, move |conversation, store| {
                let (result, session) = conversation
                    .commit(|session| store.record_process_exit(session, &origin, exit));
                if result.is_ok() {
                    deliver(ChatEvent::SessionUpdated { session });
                }
                result
            })
            .await
    }

    pub async fn queue(&self, origin: &TaskOrigin) -> io::Result<()> {
        let origin = origin.clone();
        self.conversation
            .persist(&self.store, move |conversation, store| {
                conversation.queue_tool_execution(store, &origin)
            })
            .await
    }

    pub async fn start(&self, origin: &TaskOrigin) -> io::Result<()> {
        let origin = origin.clone();
        self.conversation
            .persist(&self.store, move |conversation, store| {
                conversation.start_tool_execution(store, &origin)
            })
            .await
    }

    pub async fn finish(&self, completion: ToolCompletion) -> io::Result<()> {
        let deliver = Arc::clone(&self.deliver);
        self.conversation
            .persist(&self.store, move |conversation, store| {
                let result = conversation.receive_tool_completion(store, completion);
                if result.is_ok() {
                    deliver(ChatEvent::SessionUpdated {
                        session: conversation.snapshot(),
                    });
                }
                result
            })
            .await
    }
}

pub trait ToolDispatcher: Sync {
    fn prepare_turn(&self, cancel: &CancellationToken) -> impl Future<Output = ()> + Send;

    fn declarations(&self, session: &Session) -> ToolDeclarations;

    fn select_tools<'a>(
        &self,
        session: &Session,
        queued: impl Iterator<Item = &'a str>,
        tools: &mut ToolDeclarations,
    ) -> usize;

    fn voice_only(&self, invocation: &ToolInvocation) -> bool;

    fn start_opening(
        &self,
        arguments: &str,
        call_id: &str,
        destination: &TurnDestination,
        cancel: &CancellationToken,
    ) -> Option<SpeechOpening>;

    fn developer_guidance(&self, _selection: &ModelSelection) -> Cow<'static, str> {
        Cow::Borrowed("")
    }

    fn refresh_memory(&self, _context: &mut EffectiveContext, _turn: TurnId) {}

    fn captures_history(&self, _invocation: &ToolInvocation) -> bool {
        false
    }

    fn is_main_assistant(&self) -> bool {
        false
    }

    fn is_delegation_call(_item: &Value) -> bool {
        false
    }

    fn collaboration_failure(&self) -> Option<String> {
        None
    }

    fn record_at_boundary<R>(&self, record: impl FnOnce(bool) -> R) -> R {
        record(false)
    }

    fn finish_stopping(
        &self,
        _destination: &TurnDestination,
    ) -> impl Future<Output = Result<(), String>> {
        async { Ok(()) }
    }

    fn receive_collaboration(
        &self,
        _destination: &TurnDestination,
        _turn: TurnId,
    ) -> Result<bool, String> {
        Ok(false)
    }

    fn dispatch(
        &self,
        invocation: ToolInvocation,
        destination: ToolDestination,
        cancel: CancellationToken,
    ) -> oneshot::Receiver<Result<(), String>>;
}

pub(crate) fn admit(
    session: &Session,
    turn: TurnId,
    reply: &Reply,
    declarations: &ToolDeclarations,
) -> Result<Vec<ToolInvocation>, String> {
    let ResponseResult::Completed(items) = &reply.result else {
        return Ok(Vec::new());
    };
    let mut seen = HashSet::new();
    items
        .iter()
        .filter(|item| item["type"] == "function_call")
        .map(|item| {
            let field = |key: &str| {
                item[key]
                    .as_str()
                    .filter(|text| !text.is_empty())
                    .ok_or_else(|| format!("工具调用缺少有效的 {key}"))
            };
            let call_id = field("call_id")?;
            let name = field("name")?;
            let arguments = field("arguments")?;
            let namespace = item["namespace"]
                .as_str()
                .filter(|namespace| *namespace != "functions");
            if item["status"]
                .as_str()
                .is_some_and(|status| status != "completed")
            {
                return Err(format!("工具调用 {call_id} 尚未完成"));
            }
            let scope = match namespace {
                None => declarations.items.as_slice(),
                Some(namespace) => declarations
                    .items
                    .iter()
                    .find(|tool| tool["type"] == "namespace" && tool["name"] == namespace)
                    .and_then(|tool| tool["tools"].as_array())
                    .map_or(&[][..], Vec::as_slice),
            };
            let declaration = scope
                .iter()
                .find(|tool| tool["type"] == "function" && tool["name"] == name)
                .ok_or_else(|| {
                    if namespace.is_none()
                        && name.starts_with("mcp_")
                        && (name.ends_with("_invoke") || name.ends_with("_search"))
                    {
                        format!(
                            "MCP 工具入口 {name} 已过期或未获授权，请重新检查服务器连接与可用工具。"
                        )
                    } else {
                        format!("模型调用了本次请求未声明的工具 {name}")
                    }
                })?;
            let asynchronous = match item.get("async") {
                None => false,
                Some(value) => value
                    .as_bool()
                    .ok_or_else(|| format!("工具 {name} 的 async 标记无效"))?,
            };
            if asynchronous && declaration["async"] != true {
                return Err(format!("同步工具 {name} 返回了异步调用"));
            }
            if !seen.insert(call_id)
                || session
                    .tool_tasks()
                    .values()
                    .any(|task| task.origin.call_id == call_id)
            {
                return Err(format!("重复的工具调用 {call_id}"));
            }
            let mut task = ToolTask::register(
                TaskOrigin {
                    session: session.id,
                    turn,
                    task: TaskId::new_v4(),
                    execution: ExecutionId::new_v4(),
                    call_id: call_id.to_owned(),
                },
                session.directory.clone(),
            );
            task.name = namespace.map_or_else(
                || name.to_owned(),
                |namespace| format!("{namespace}.{name}"),
            );
            task.asynchronous =
                asynchronous || task.name == agentelier_agent_session_store::QUESTION_TOOL;
            let mut arguments = arguments.to_owned();
            let mut task_intent = None;
            if (declaration["async"] == true || task.name == "exec_command")
                && declaration["parameters"]["properties"]
                    .get("task_intent")
                    .is_some()
                && let Ok(Value::Object(mut fields)) = serde_json::from_str(&arguments)
                && let Some(intent) = fields.remove("task_intent")
            {
                task_intent = intent
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                arguments = Value::Object(fields).to_string();
            }
            Ok(ToolInvocation {
                task,
                task_intent,
                arguments,
                opening: None,
                mcp_target: match namespace {
                    None => declarations.mcp_targets.get(name).cloned(),
                    Some(_) => None,
                },
            })
        })
        .collect()
}
