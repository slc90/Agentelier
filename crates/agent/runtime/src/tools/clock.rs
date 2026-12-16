use super::{ToolDefinition, ToolResult};
use agentelier_agent_session_store::{TaskExecution, TaskResources};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

pub(super) fn current_definition() -> ToolDefinition {
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": "clock.curr_time", "strict": true,
            "description": "Read the current UTC time.",
            "parameters": {"type": "object", "properties": {}, "additionalProperties": false}
        }),
        run: Arc::new(|_, _, _| {
            Box::pin(async {
                let now = OffsetDateTime::now_utc()
                    .format(&Rfc3339)
                    .unwrap_or_else(|error| panic!("Unable to format current UTC time: {error}"));
                result(TaskExecution::Succeeded, json!({"current_time": now}))
            })
        }),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sleep {
    duration_ms: u64,
}

pub(super) fn sleep_definition() -> ToolDefinition {
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": "clock.sleep", "strict": true,
            "description": "Wait for the specified duration or until the user adds a message to this turn.",
            "parameters": {
                "type": "object", "required": ["duration_ms"], "additionalProperties": false,
                "properties": {"duration_ms": {"type": "integer", "minimum": 0}}
            }
        }),
        run: Arc::new(|invocation, cancel, destination| {
            Box::pin(async move {
                let arguments: Sleep = match serde_json::from_str(&invocation.arguments) {
                    Ok(arguments) => arguments,
                    Err(error) => {
                        return result(TaskExecution::Failed, json!({"error": error.to_string()}));
                    }
                };
                let started = tokio::time::Instant::now();
                let Some(deadline) =
                    started.checked_add(Duration::from_millis(arguments.duration_ms))
                else {
                    return result(
                        TaskExecution::Failed,
                        json!({"error": "等待时长超过可表示范围。"}),
                    );
                };
                tokio::select! {
                    biased;
                    () = cancel.cancelled() => result(TaskExecution::Cancelled, json!({"cancelled": true})),
                    () = destination.wait_for_user() => result(
                        TaskExecution::Succeeded,
                        json!({"elapsed_ms": started.elapsed().as_millis() as u64, "woken_by": "user_input"}),
                    ),
                    () = tokio::time::sleep_until(deadline) => result(
                        TaskExecution::Succeeded,
                        json!({"elapsed_ms": started.elapsed().as_millis() as u64}),
                    ),
                }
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
