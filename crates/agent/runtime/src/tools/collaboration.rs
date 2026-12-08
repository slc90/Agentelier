use super::{Handler, ToolResult, ToolRuntime};
use agentelier_agent_codex_client::CodexClient;
use agentelier_agent_models::ModelSelection;
use agentelier_agent_session_store::{
    DelegatedTask, DelegationStatus, MessageId, ReplyStatus, SessionId, TaskExecution, TaskId,
    TaskResources, UserMessage,
};
use agentelier_agent_turns::{
    QueuedUser, SessionManager, SessionTarget, ToolDeclarations, ToolDestination, ToolDispatcher,
    ToolInvocation,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, MutexGuard, Weak},
};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

const MAX_AGENTS: usize = 32;
const MAX_ACTIVE_AGENTS: usize = 4;
const NAMESPACE: &str = "agentelier_collaboration";

pub(super) fn is_tool(name: &str) -> bool {
    operation(name).is_some()
}

fn operation(name: &str) -> Option<&str> {
    let (namespace, name) = name.split_once('.')?;
    (namespace == NAMESPACE).then_some(name)
}

const EXPLICIT_DELEGATION: &str = "Delegate only when the user requests delegation for the current task. Follow any requested division of work and give each child a concrete assignment. Keep edits to shared files in disjoint scopes.";
const ULTRA_DELEGATION: &str = "Actively consider delegating independent work when it will improve speed or quality. Choose a concrete assignment for each child and continue your own work in parallel. Keep edits to shared files in disjoint scopes. The user's explicit instructions about whether and how to delegate take precedence.";

#[derive(Default)]
pub(super) struct Collaborations(Mutex<HashMap<SessionId, Weak<Collaboration>>>);

impl Collaborations {
    fn entries(&self) -> MutexGuard<'_, HashMap<SessionId, Weak<Collaboration>>> {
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
        entries.retain(|_, entry| entry.strong_count() != 0);
        let control = entries
            .get(&session)
            .and_then(Weak::upgrade)
            .unwrap_or_else(|| {
                let control = Arc::new(Collaboration {
                    session,
                    client,
                    shutdown: shutdown.clone(),
                    active: Mutex::default(),
                });
                entries.insert(session, Arc::downgrade(&control));
                control
            });
        SessionTools {
            runtime: Arc::clone(runtime),
            control,
            child: None,
        }
    }

    pub(super) fn has_work(&self, id: SessionId) -> bool {
        self.entries()
            .get(&id)
            .and_then(Weak::upgrade)
            .is_some_and(|control| !control.active().is_empty())
    }

    pub(super) fn add_busy_sessions(&self, sessions: &mut HashSet<SessionId>) {
        for (&id, control) in self.entries().iter() {
            if let Some(control) = control.upgrade() {
                let active = control.active();
                if !active.is_empty() {
                    sessions.retain(|session| !active.contains(session));
                    sessions.insert(id);
                }
            }
        }
    }
}

struct Collaboration {
    session: SessionId,
    client: Arc<CodexClient>,
    shutdown: CancellationToken,
    active: Mutex<HashSet<SessionId>>,
}

impl Collaboration {
    fn active(&self) -> MutexGuard<'_, HashSet<SessionId>> {
        self.active
            .lock()
            .unwrap_or_else(|_| panic!("Collaboration lock was poisoned"))
    }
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
    authorized: Arc<ToolDeclarations>,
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

impl ToolDispatcher for SessionTools {
    fn declarations(&self, model: &str) -> ToolDeclarations {
        if let Some(child) = &self.child {
            return (*child.authorized).clone();
        }
        let mut tools = self.runtime.declarations(model);
        tools.items.push(json!({
            "type": "namespace",
            "name": NAMESPACE,
            "description": "Coordinate work within the current chat session.",
            "tools": [
                declaration("spawn_agent",
                    "Delegate a concrete independent task. Returns agent and task IDs after admission while the child works in parallel.",
                    json!({
                        "name": {"type": "string"}, "task": {"type": "string"},
                        "inherit_history": {"type": "boolean", "description": "Start with the conversation seen by this request. Defaults to false."}
                    }), &["name", "task"]),
                declaration("agent_status",
                    "Read the names and execution states of tasks for a child agent. Omit agent_id to list tasks in this session.",
                    json!({"agent_id": {"type": "string"}}), &[])
            ]
        }));
        tools
    }

    fn developer_guidance(&self, selection: &ModelSelection) -> &'static str {
        if self.child.is_some() {
            "You are a child agent in this chat. Work on the assigned task only, within the user's authorization and the scope your parent delegated. Keep shared edits within your assignment. Return findings and any limitations to your parent."
        } else if selection.effort == "ultra" {
            tracing::debug!(session = %self.control.session, "为当前 Ultra 请求附加主动委派指导");
            ULTRA_DELEGATION
        } else {
            EXPLICIT_DELEGATION
        }
    }

    fn captures_history(&self, invocation: &ToolInvocation) -> bool {
        operation(&invocation.task.name) == Some("spawn_agent")
            && serde_json::from_str::<SpawnArguments>(&invocation.arguments)
                .is_ok_and(|arguments| arguments.inherit_history)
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
                let result = match operation(&call.task.name) {
                    Some("spawn_agent") => tools.spawn(&call, &cancel, destination),
                    Some("agent_status") => tools.status(&call, &destination),
                    _ => panic!("Unknown collaboration tool {}", call.task.name),
                };
                Box::pin(async move { tool_result(result) })
            }))
        } else {
            None
        };
        self.runtime
            .dispatch(invocation, destination, cancel, handler)
    }
}

impl SessionTools {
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
    ) -> Result<Arc<agentelier_agent_session_store::Session>, String> {
        let source = destination.snapshot();
        if self.child.is_some()
            || call.task.origin.session != self.control.session
            || source.id != self.control.session
        {
            return Err("此协作操作仅限当前会话的主助手。".to_owned());
        }
        Ok(source)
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
        let mut active = self.control.active();
        if self.control.shutdown.is_cancelled() || cancel.is_cancelled() {
            return Err("会话已停止接纳子任务。".to_owned());
        }
        let source = destination.snapshot();
        if source.delegations().len() >= MAX_AGENTS {
            return Err(format!(
                "会话已达到累计创建上限（{MAX_AGENTS} 个子 Agent）。"
            ));
        }
        if active.len() >= MAX_ACTIVE_AGENTS {
            return Err(format!(
                "会话已达到并发执行上限（{MAX_ACTIVE_AGENTS} 个子 Agent）。"
            ));
        }
        let agent = SessionId::new_v4();
        let task = DelegatedTask {
            id: TaskId::new_v4(),
            agent,
            parent_turn: origin.turn,
            name: name.to_owned(),
            instructions: instructions.to_owned(),
            status: DelegationStatus::Running,
        };
        let target = SessionTarget::New(Arc::new(source.delegated(agent, name)));
        let mut authorized = destination.request_tools().clone();
        authorized
            .items
            .retain(|tool| tool["type"] != "namespace" || tool["name"] != NAMESPACE);
        destination
            .commit(|store, session| store.register_delegation(session, task.clone()))
            .map_err(|error| format!("无法登记子 Agent：{error}"))?;
        assert!(active.insert(agent), "Duplicate delegated agent {agent}");
        let accepted = json!({"agent_id": agent, "task_id": task.id});
        let tools = Self {
            runtime: Arc::clone(&self.runtime),
            control: Arc::clone(&self.control),
            child: Some(ChildTools {
                agent,
                authorized: Arc::new(authorized),
            }),
        };
        self.runtime.spawn_delegated(async move {
            tools.run_child(destination, target, task, history).await;
        });
        Ok(accepted)
    }

    async fn run_child(
        &self,
        parent: ToolDestination,
        target: SessionTarget,
        task: DelegatedTask,
        history: Option<Vec<Value>>,
    ) {
        let child = self
            .child
            .as_ref()
            .unwrap_or_else(|| panic!("Delegated turn has no child identity"));
        let store = Arc::new(parent.delegated_histories());
        let user = QueuedUser::new(
            UserMessage {
                id: MessageId::new_v4(),
                text: format!("Delegated task: {}\n\n{}", task.name, task.instructions),
            },
            Vec::new(),
            Vec::new(),
        );
        tracing::debug!(session = %self.control.session, agent = %child.agent, task = %task.id, "开始执行子任务");
        let outcome = SessionManager::run_delegated(
            &self.control.client,
            &store,
            target,
            &self.control.shutdown,
            self,
            user,
            history,
        )
        .await;
        let status = match self.runtime.finish_delegated(child.agent).await {
            Err(reason) => DelegationStatus::Failed(format!("无法确认子任务工具收尾：{reason}")),
            Ok(()) => match outcome {
                Some((session, ReplyStatus::Completed)) => {
                    let answer = session
                        .turns
                        .last()
                        .and_then(|turn| turn.last_reply())
                        .map(|reply| reply.text.clone())
                        .unwrap_or_else(|| {
                            panic!("Completed delegated task {} has no reply", task.id)
                        });
                    DelegationStatus::Completed(answer)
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
        let mut active = self.control.active();
        let saved =
            parent.commit(|store, session| store.finish_delegation(session, task.id, status));
        agentelier_agent_session_store::expect_execution(
            self.control.session,
            "delegation_finished",
            saved,
        );
        tracing::debug!(session = %self.control.session, agent = %child.agent, task = %task.id, "子任务已保存终态");
        assert!(
            active.remove(&child.agent),
            "Delegated agent {} lost its slot",
            child.agent
        );
    }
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
