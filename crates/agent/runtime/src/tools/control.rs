use super::{ToolDefinition, ToolResult, process::Processes};
use agentelier_agent_session_store::{TaskExecution, TaskId, TaskResources};
use agentelier_agent_turns::ToolDestination;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeSet, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

const WAIT_LIMIT_MS: u64 = 30_000;

pub(super) fn list_definition(processes: &Arc<Processes>) -> ToolDefinition {
    let processes = Arc::clone(processes);
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": "list_async_tasks", "strict": true,
            "description": "List previously admitted asynchronous tasks in this chat. Use task_id for task control and session_id for write_stdin.",
            "parameters": {"type": "object", "properties": {}, "additionalProperties": false}
        }),
        run: Arc::new(move |_, _, destination| {
            let processes = Arc::clone(&processes);
            Box::pin(async move {
                let session = destination.snapshot();
                let running = processes.task_processes(session.id);
                let tasks: Vec<_> = session.tool_tasks().values().filter(|task| task.asynchronous)
                    .map(|task| {
                        let process = running.get(&task.origin.task);
                        json!({
                            "task_id": task.origin.task,
                            "call_id": task.origin.call_id,
                            "turn_id": task.origin.turn,
                            "execution_id": task.origin.execution,
                            "name": task.name,
                            "directory": task.directory,
                            "execution": task.execution,
                            "resources": process.map_or(task.resources, |(_, resources)| *resources),
                            "result_persistence": task.persistence,
                            "output_id": task.output_id,
                            "delivery": task.delivery,
                            "session_id": process.map(|(id, _)| id),
                        })
                    }).collect();
                result(TaskExecution::Succeeded, json!({"tasks": tasks}))
            })
        }),
    }
}

fn result(execution: TaskExecution, output: Value) -> ToolResult {
    ToolResult {
        execution,
        resources: TaskResources::None,
        text: output.to_string(),
        attachments: Vec::new(),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum WaitMode {
    Any,
    All,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WaitArguments {
    task_ids: BTreeSet<TaskId>,
    mode: WaitMode,
    timeout_ms: Option<u64>,
}

pub(super) fn wait_definition() -> ToolDefinition {
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": "wait_for_tasks", "strict": false,
            "description": "Wait for a result from any or all of these asynchronous task_ids in this chat. A timeout leaves the tasks running.",
            "parameters": {
                "type": "object", "required": ["task_ids", "mode"], "additionalProperties": false,
                "properties": {
                    "task_ids": {"type": "array", "items": {"type": "string"}, "minItems": 1},
                    "mode": {"type": "string", "enum": ["any", "all"]},
                    "timeout_ms": {"type": "integer", "minimum": 0, "maximum": WAIT_LIMIT_MS}
                }
            }
        }),
        run: Arc::new(|invocation, cancel, destination| {
            Box::pin(async move {
                let arguments: WaitArguments = match serde_json::from_str(&invocation.arguments) {
                    Ok(arguments) => arguments,
                    Err(error) => {
                        return result(TaskExecution::Failed, json!({"error": error.to_string()}));
                    }
                };
                wait(arguments, destination, cancel).await
            })
        }),
    }
}

async fn wait(
    arguments: WaitArguments,
    destination: ToolDestination,
    cancel: CancellationToken,
) -> ToolResult {
    if arguments.task_ids.is_empty() {
        return result(
            TaskExecution::Failed,
            json!({"error": "至少指定一个异步任务。"}),
        );
    }
    let mut updates = destination.subscribe();
    let deadline = tokio::time::Instant::now()
        + Duration::from_millis(
            arguments
                .timeout_ms
                .unwrap_or(WAIT_LIMIT_MS)
                .min(WAIT_LIMIT_MS),
        );
    loop {
        let session = destination.snapshot();
        let mut completed = Vec::new();
        let mut pending = Vec::new();
        for id in &arguments.task_ids {
            let Some(task) = session
                .tool_tasks()
                .get(id)
                .filter(|task| task.asynchronous)
            else {
                return result(
                    TaskExecution::Failed,
                    json!({"error": "当前会话没有该异步任务。", "task_id": id}),
                );
            };
            if task.result.is_some() {
                completed.push(id);
            } else {
                pending.push(id);
            }
        }
        let ready = match arguments.mode {
            WaitMode::Any => !completed.is_empty(),
            WaitMode::All => pending.is_empty(),
        };
        let timed_out = tokio::time::Instant::now() >= deadline;
        if ready || timed_out {
            return result(
                TaskExecution::Succeeded,
                json!({
                    "timed_out": timed_out && !ready, "completed": completed, "pending": pending,
                }),
            );
        }
        tokio::select! {
            biased;
            () = cancel.cancelled() => return result(TaskExecution::Cancelled, json!({"cancelled": true})),
            changed = updates.changed() => {
                assert!(changed.is_ok(), "Tool wait lost its owning conversation");
            }
            () = tokio::time::sleep_until(deadline) => {}
        }
    }
}
