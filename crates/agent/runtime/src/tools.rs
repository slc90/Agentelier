use agentelier_agent_session_store::{
    TaskExecution, TaskResources, ToolAttachment, ToolCompletion,
};
use agentelier_agent_turns::{ToolDestination, ToolDispatcher, ToolInvocation};
use serde_json::Value;
use std::{
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard},
};
use tokio::{
    sync::{Notify, oneshot},
    task::JoinSet,
};
use tokio_util::sync::CancellationToken;

type ToolFuture = Pin<Box<dyn Future<Output = ToolResult>>>;

struct ToolDefinition {
    declaration: Value,
    run: fn(ToolInvocation, CancellationToken) -> ToolFuture,
}

struct ToolResult {
    execution: TaskExecution,
    resources: TaskResources,
    text: String,
    attachments: Vec<ToolAttachment>,
}

#[derive(Default)]
pub(crate) struct ToolRuntime {
    definitions: Vec<ToolDefinition>,
    jobs: Mutex<JoinSet<()>>,
    completed: Arc<Notify>,
}

impl ToolRuntime {
    fn jobs(&self) -> MutexGuard<'_, JoinSet<()>> {
        self.jobs
            .lock()
            .unwrap_or_else(|_| panic!("Tool runtime lock was poisoned"))
    }

    pub(crate) async fn reap_ready(&self) {
        self.completed.notified().await;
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
    }
}

impl ToolDispatcher for ToolRuntime {
    fn declarations(&self, model: &str) -> Vec<Value> {
        self.definitions
            .iter()
            .map(|definition| {
                let mut declaration = definition.declaration.clone();
                if model != "gpt-6.2-sol"
                    && let Some(fields) = declaration.as_object_mut()
                {
                    fields.remove("async");
                }
                declaration
            })
            .collect()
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
        let run = definition.run;
        let completed = Arc::clone(&self.completed);
        let (reply, receiver) = oneshot::channel();
        self.jobs().spawn_local(async move {
            let _notify = JobCompleted(completed);
            let result = async {
                let output = if cancel.is_cancelled() {
                    ToolResult {
                        execution: TaskExecution::Cancelled, resources: TaskResources::None,
                        text: "工具已在启动前取消。".to_owned(), attachments: Vec::new(),
                    }
                } else {
                    destination.start(&origin).map_err(|error| format!("无法保存工具启动记录：{error}"))?;
                    run(invocation, cancel).await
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
