use super::{ActiveTools, ToolDefinition, ToolResult, process::Processes};
use agentelier_agent_session_store::{TaskExecution, TaskId, TaskResources, ToolTask};
use agentelier_agent_turns::ToolDestination;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeSet, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

const WAIT_LIMIT_MS: u64 = 30_000;
// Detailed rows contain multiple UUIDs and a working directory.
const HISTORY_PAGE_SIZE: usize = 4;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListArguments {
    before_task_id: Option<TaskId>,
}

pub(super) fn list_definition(processes: &Arc<Processes>) -> ToolDefinition {
    let processes = Arc::clone(processes);
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": "list_async_tasks", "strict": false,
            "description": "List active tasks and recent async results in this chat. For older results only, pass next_before_task_id as before_task_id. Use task_id for control and session_id for write_stdin.",
            "parameters": {"type": "object", "properties": {"before_task_id":{"type":"string"}}, "additionalProperties": false}
        }),
        run: Arc::new(move |invocation, _, destination| {
            let processes = Arc::clone(&processes);
            Box::pin(async move {
                let args: ListArguments = match serde_json::from_str(&invocation.arguments) {
                    Ok(args) => args,
                    Err(error) => {
                        return result(TaskExecution::Failed, json!({"error": error.to_string()}));
                    }
                };
                let session = destination.snapshot();
                let outputs = session.tool_outputs();
                // Use append order so new completions cannot shift a page offset.
                let end = if let Some(id) = args.before_task_id {
                    let Some(index) = outputs.iter().rposition(|output| {
                        output.origin.task == id && session.tool_tasks()[&id].asynchronous
                    }) else {
                        return result(
                            TaskExecution::Failed,
                            json!({"error":"当前会话没有该异步任务的输出。"}),
                        );
                    };
                    index
                } else {
                    outputs.len()
                };
                let running = processes.task_processes(session.id);
                let active = |task: &ToolTask| {
                    task.output_id.is_none()
                        || task.resources != TaskResources::None
                        || running.contains_key(&task.origin.task)
                };
                let mut history = outputs[..end]
                    .iter()
                    .rev()
                    .map(|output| &session.tool_tasks()[&output.origin.task])
                    .filter(|task| task.asynchronous && !active(task));
                let page: Vec<_> = history.by_ref().take(HISTORY_PAGE_SIZE).collect();
                let next = history
                    .next()
                    .and_then(|_| page.last().map(|task| task.origin.task));
                let tasks: Vec<_> = session.tool_tasks().values()
                    .filter(|task| args.before_task_id.is_none() && task.asynchronous && active(task))
                    .chain(page)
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
                result(
                    TaskExecution::Succeeded,
                    json!({"tasks": tasks, "next_before_task_id": next}),
                )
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CancelArguments {
    task_ids: BTreeSet<TaskId>,
}

pub(super) fn cancel_definition(
    active: &Arc<ActiveTools>,
    processes: &Arc<Processes>,
) -> ToolDefinition {
    let active = Arc::clone(active);
    let processes = Arc::clone(processes);
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": "cancel_async_tasks", "strict": true,
            "description": "Stop selected asynchronous tasks and their live processes in this chat. Reports the stop signals, the original call result, and confirmed process exit separately.",
            "parameters": {
                "type": "object", "required": ["task_ids"], "additionalProperties": false,
                "properties": {"task_ids": {"type": "array", "items": {"type": "string"}, "minItems": 1}}
            }
        }),
        run: Arc::new(move |invocation, cancel, destination| {
            let active = Arc::clone(&active);
            let processes = Arc::clone(&processes);
            Box::pin(async move {
                let arguments: CancelArguments = match serde_json::from_str(&invocation.arguments) {
                    Ok(arguments) => arguments,
                    Err(error) => {
                        return result(TaskExecution::Failed, json!({"error": error.to_string()}));
                    }
                };
                cancel_tasks(arguments, &active, &processes, destination, &cancel).await
            })
        }),
    }
}

async fn cancel_tasks(
    arguments: CancelArguments,
    active: &ActiveTools,
    processes: &Processes,
    destination: ToolDestination,
    cancel: &CancellationToken,
) -> ToolResult {
    if arguments.task_ids.is_empty() {
        return result(
            TaskExecution::Failed,
            json!({"error": "至少指定一个异步任务。"}),
        );
    }
    let session = destination.snapshot();
    let mut targets = Vec::new();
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
        targets.push(task.origin.clone());
    }
    drop(session);
    let mut stopping = Vec::new();
    let mut errors = Vec::new();
    for origin in targets {
        let tool = active.get(&origin);
        if let Some(tool) = &tool {
            let recorded = destination.cancelling(&origin).await;
            tool.cancel.cancel();
            if let Err(error) = recorded {
                errors.push(json!({"task_id": origin.task, "error": error.to_string()}));
            }
        }
        let process = processes.stop_task(&origin);
        stopping.push((origin, tool, process));
    }
    let cleanup = async {
        for (origin, tool, process) in &stopping {
            if let Some(tool) = tool {
                tool.done.cancelled().await;
            }
            if let Some((process, _)) = process
                && let Err(error) = process.wait_for_cleanup().await
            {
                errors.push(json!({"task_id": origin.task, "error": error}));
            }
        }
    };
    tokio::select! {
        biased;
        () = cancel.cancelled() => return result(TaskExecution::Cancelled, json!({"cancelled": true})),
        () = cleanup => {}
    }
    let session = destination.snapshot();
    let tasks: Vec<_> = stopping
        .into_iter()
        .map(|(origin, tool, process)| {
            let id = origin.task;
            let task = &session.tool_tasks()[&id];
            if task.result.is_none() {
                errors.push(json!({"task_id": id, "error": "任务终态尚未可靠保存。"}));
            }
            json!({
                "task_id": id,
                "execution_cancel_signalled": tool.is_some(),
                "process_stop_signalled": process.is_some_and(|(_, signalled)| signalled),
                "process_exit": task.process_exit,
                "execution": task.execution,
                "resources": task.resources,
                "persistence": task.persistence,
            })
        })
        .collect();
    let execution = if errors.is_empty() {
        TaskExecution::Succeeded
    } else {
        TaskExecution::Failed
    };
    result(execution, json!({"tasks": tasks, "errors": errors}))
}
