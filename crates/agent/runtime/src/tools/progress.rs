use super::{ToolDefinition, ToolResult};
use agentelier_agent_context::TaskProgress;
use agentelier_agent_session_store::{TaskExecution, TaskResources};
use serde_json::json;
use std::sync::Arc;

pub(super) fn definition() -> ToolDefinition {
    ToolDefinition {
        declaration: json!({
            "type":"function", "name":TaskProgress::NAME, "strict":true,
            "description":"For long multi-step work, replace the current turn's progress note after meaningful milestones or changes of direction. It survives context compaction. Include verified outcomes and outstanding checks. Keep all fields together under 4096 UTF-8 bytes. No secrets, raw tool output or private reasoning. Skip for simple tasks.",
            "parameters":{"type":"object","additionalProperties":false,
                "properties":{
                    "goal":{"type":"string"},
                    "constraints":{"type":"string"},
                    "completed":{"type":"string"},
                    "remaining":{"type":"string"}
                },
                "required":["goal","constraints","completed","remaining"]
            }
        }),
        run: Arc::new(|invocation, _, _| {
            Box::pin(async move {
                // The committed call and its success receipt are the turn-local record.
                let (execution, text) = match TaskProgress::parse(&invocation.arguments) {
                    Ok(_) => (TaskExecution::Succeeded, "已更新本轮任务进度。".to_owned()),
                    Err(error) => (TaskExecution::Failed, error),
                };
                ToolResult {
                    execution,
                    resources: TaskResources::None,
                    text,
                    attachments: Vec::new(),
                }
            })
        }),
    }
}
