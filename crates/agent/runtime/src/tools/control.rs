use super::{ToolDefinition, ToolResult, process::Processes};
use agentelier_agent_session_store::{TaskExecution, TaskResources};
use serde_json::{Value, json};
use std::sync::Arc;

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
