use agentelier_agent_session_store::{
    SessionId, TaskExecution, TaskResources, ToolAttachment, ToolCompletion,
};
use agentelier_agent_turns::{ToolDestination, ToolDispatcher, ToolInvocation};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard, Weak},
};
use tokio::{
    sync::{Notify, OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock, oneshot},
    task::JoinSet,
};
use tokio_util::sync::CancellationToken;

mod clock;
mod control;
mod patch;
mod process;
mod view_image;

type ToolFuture = Pin<Box<dyn Future<Output = ToolResult>>>;
type Handler =
    dyn Fn(ToolInvocation, CancellationToken, ToolDestination) -> ToolFuture + Send + Sync;

struct ToolDefinition {
    declaration: Value,
    run: Arc<Handler>,
}

struct ToolResult {
    execution: TaskExecution,
    resources: TaskResources,
    text: String,
    attachments: Vec<ToolAttachment>,
}

enum Admission {
    Independent,
    Control,
    Shared(Arc<RwLock<()>>),
    Exclusive(Arc<RwLock<()>>),
}

enum Permit {
    Independent,
    Shared { _guard: OwnedRwLockReadGuard<()> },
    Exclusive { _guard: OwnedRwLockWriteGuard<()> },
}

impl Admission {
    async fn wait(self) -> Permit {
        match self {
            Self::Independent | Self::Control => Permit::Independent,
            Self::Shared(lock) => Permit::Shared {
                _guard: lock.read_owned().await,
            },
            Self::Exclusive(lock) => Permit::Exclusive {
                _guard: lock.write_owned().await,
            },
        }
    }
}

pub(crate) struct ToolRuntime {
    definitions: Vec<ToolDefinition>,
    processes: Arc<process::Processes>,
    jobs: Mutex<JoinSet<()>>,
    completed: Arc<Notify>,
    permits: Mutex<HashMap<SessionId, Weak<RwLock<()>>>>,
}

impl Default for ToolRuntime {
    fn default() -> Self {
        let completed = Arc::new(Notify::new());
        let processes = Arc::new(process::Processes::new(Arc::clone(&completed)));
        Self {
            definitions: vec![
                process::exec_definition(&processes),
                process::stdin_definition(&processes),
                patch::definition(),
                view_image::definition(),
                clock::current_definition(),
                clock::sleep_definition(),
                control::list_definition(&processes),
                control::wait_definition(),
            ],
            processes,
            jobs: Mutex::default(),
            completed,
            permits: Mutex::default(),
        }
    }
}

impl ToolRuntime {
    fn admission(&self, session: SessionId, name: &str) -> Admission {
        match name {
            "exec_command" | "write_stdin" | "clock.curr_time" | "clock.sleep" => {
                Admission::Independent
            }
            "list_async_tasks" | "wait_for_tasks" | "cancel_async_tasks" => Admission::Control,
            _ => {
                let mut permits = self
                    .permits
                    .lock()
                    .unwrap_or_else(|_| panic!("Tool permit registry lock was poisoned"));
                permits.retain(|_, lock| lock.strong_count() != 0);
                let lock = match permits.get(&session).and_then(Weak::upgrade) {
                    Some(lock) => lock,
                    None => {
                        let lock = Arc::new(RwLock::new(()));
                        permits.insert(session, Arc::downgrade(&lock));
                        lock
                    }
                };
                if name == "view_image" {
                    Admission::Shared(lock)
                } else {
                    Admission::Exclusive(lock)
                }
            }
        }
    }

    fn jobs(&self) -> MutexGuard<'_, JoinSet<()>> {
        self.jobs
            .lock()
            .unwrap_or_else(|_| panic!("Tool runtime lock was poisoned"))
    }

    pub(crate) async fn reap_ready(&self) {
        self.completed.notified().await;
        self.processes.reap_ready();
        let mut jobs = self.jobs();
        while let Some(result) = jobs.try_join_next() {
            result.unwrap_or_else(|error| panic!("Tool execution failed: {error}"));
        }
    }

    pub(crate) async fn drain(&self) {
        let mut jobs = std::mem::take(&mut *self.jobs());
        while let Some(result) = jobs.join_next().await {
            result.unwrap_or_else(|error| panic!("Tool execution failed during shutdown: {error}"));
        }
        self.processes.drain().await;
    }
}

impl ToolDispatcher for ToolRuntime {
    fn declarations(&self, model: &str) -> Vec<Value> {
        let mut clock_tools = Vec::new();
        let mut declarations: Vec<_> = self
            .definitions
            .iter()
            .filter_map(|definition| {
                let mut declaration = definition.declaration.clone();
                if let Some(name) = declaration["name"]
                    .as_str()
                    .and_then(|name| name.strip_prefix("clock."))
                {
                    declaration["name"] = json!(name);
                    clock_tools.push(declaration);
                    return None;
                }
                if model != "gpt-6.2-sol"
                    && let Some(fields) = declaration.as_object_mut()
                {
                    fields.remove("async");
                }
                Some(declaration)
            })
            .collect();
        declarations.push(json!({
            "type": "namespace", "name": "clock", "description": "Read the clock or wait for a duration.",
            "tools": clock_tools,
        }));
        if model.starts_with("gpt-6") {
            declarations.push(json!({"type": "web_search"}));
        }
        declarations
    }

    fn dispatch(
        &self,
        invocation: ToolInvocation,
        destination: ToolDestination,
        cancel: CancellationToken,
    ) -> oneshot::Receiver<Result<(), String>> {
        let name = &invocation.task.name;
        let definition = self
            .definitions
            .iter()
            .find(|definition| definition.declaration["name"] == *name)
            .unwrap_or_else(|| panic!("Admitted tool {name} has no executor"));
        let origin = invocation.task.origin.clone();
        let admission = self.admission(origin.session, name);
        let run = Arc::clone(&definition.run);
        let completed = Arc::clone(&self.completed);
        let (reply, receiver) = oneshot::channel();
        self.jobs().spawn_local(async move {
            let _notify = JobCompleted(completed);
            let result = async {
                if matches!(admission, Admission::Shared(_) | Admission::Exclusive(_)) {
                    destination.queue(&origin).map_err(|error| format!("无法保存工具排队记录：{error}"))?;
                }
                let permit = tokio::select! {
                    biased;
                    () = cancel.cancelled() => None,
                    permit = admission.wait() => Some(permit),
                };
                let output = if let Some(_permit) = permit {
                    destination.start(&origin).map_err(|error| format!("无法保存工具启动记录：{error}"))?;
                    run(invocation, cancel, destination.clone()).await
                } else {
                    ToolResult {
                        execution: TaskExecution::Cancelled, resources: TaskResources::None,
                        text: "工具已在启动前取消。".to_owned(), attachments: Vec::new(),
                    }
                };
                tracing::debug!(session = %origin.session, task_id = %origin.task, ?output.execution, "工具任务已结束");
                destination.finish(ToolCompletion {
                    origin: origin.clone(), execution: output.execution, resources: output.resources,
                    text: output.text, attachments: output.attachments,
                }).map_err(|error| format!("工具结果交付失败：{error}"))
            }.await;
            if let Err(error) = &result {
                tracing::error!(session = %origin.session, task_id = %origin.task, %error, "会话工具任务提交失败");
            }
            drop(reply.send(result));
        });
        receiver
    }
}

struct JobCompleted(Arc<Notify>);

impl Drop for JobCompleted {
    fn drop(&mut self) {
        self.0.notify_one();
    }
}
