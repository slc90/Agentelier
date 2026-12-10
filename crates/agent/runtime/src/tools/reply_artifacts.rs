use super::{ToolDefinition, ToolResult, artifact_catalog};
use agentelier_agent_session_store::{ReplyArtifactDefinition, TaskExecution, TaskResources};
use serde_json::{Value, json};
use std::sync::Arc;

const PUBLISH: &str = "deliver_artifact";

pub(super) fn catalog_entry() -> Value {
    json!({
        "kind": "markdown",
        "description": "Formatted text for an interactive reply artifact. Supports ordinary Markdown formatting and lists.",
        "publish": PUBLISH,
        "composition": "Use as the root of an artifact. This node has no children.",
        "parameters": artifact_catalog::parameters::<ReplyArtifactDefinition>(),
        "example": {"root": {"kind": "markdown", "markdown": "**Comparison**\n\n- First option\n- Second option"}}
    })
}

pub(super) fn definition() -> ToolDefinition {
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": PUBLISH, "async": true, "strict": false,
            "description": "Publish a native reply artifact in this conversation. Call artifact_catalog() in world_execute for available nodes and examples. Insert the returned marker in its own Markdown paragraph. If publishing ultimately fails, explain the actual reason in your reply.",
            "parameters": artifact_catalog::parameters::<ReplyArtifactDefinition>()
        }),
        run: Arc::new(|invocation, cancel, destination| {
            Box::pin(async move {
                tokio::task::spawn_blocking(move || {
                    let publish = || {
                        let definition = serde_json::from_str(&invocation.arguments)
                            .map_err(|error| format!("交互产物定义无效：{error}"))?;
                        destination
                            .publish_reply_artifact(invocation.task.origin, definition)
                            .map_err(|error| error.to_string())
                    };
                    let (execution, text) = if cancel.is_cancelled() {
                        (
                            TaskExecution::Cancelled,
                            json!({"error": "交互产物交付已取消。"}),
                        )
                    } else {
                        match publish() {
                            Ok(artifact) => (
                                TaskExecution::Succeeded,
                                json!({
                                    "artifact_id": artifact.id.to_string(),
                                    "version": artifact.version,
                                    "marker": format!("::artifact[{}]", artifact.id),
                                }),
                            ),
                            Err(error) => (TaskExecution::Failed, json!({"error": error})),
                        }
                    };
                    ToolResult {
                        execution,
                        text: text.to_string(),
                        resources: TaskResources::None,
                        attachments: Vec::new(),
                    }
                })
                .await
                .unwrap_or_else(|error| panic!("Reply artifact publication worker failed: {error}"))
            })
        }),
    }
}
