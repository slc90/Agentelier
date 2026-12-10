use super::{ToolDefinition, ToolResult, artifact_catalog};
use agentelier_agent_session_store::{SliderDefinition, SliderInput, TaskExecution, TaskResources};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

mod update;
pub(super) use update::definition as update_definition;

const PUBLISH: &str = "deliver_slider";
const SQUARE_EXAMPLE: &str = r#"let squared = (value * value * 100.0).round() / 100.0;
let result = if squared == squared.floor() { squared.to_int().to_string() } else { squared.to_string() };
params.label + "² = " + result"#;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PublishArguments {
    input: SliderInput,
    #[schemars(
        description = "Rhai source taking the floating-point value and a params map with the input fields. Return a plain string."
    )]
    script: String,
}

pub(super) fn catalog_entry() -> Value {
    json!({
        "kind": "standalone_slider",
        "description": "A numerical input with a plain-text result. Drag or step with the left and right keys after focusing it. The script renders the initial value and each changed selection.",
        "publish": PUBLISH,
        "update": "update_slider",
        "query": "slider_value(artifact_id)",
        "composition": "Insert the returned marker in its own Markdown paragraph. This control has no children and cannot be nested.",
        "parameters": artifact_catalog::parameters::<PublishArguments>(),
        "example": {
            "input": {"label": "a", "min": 0, "max": 2, "step": 0.1, "initial": 1.7},
            "script": SQUARE_EXAMPLE
        }
    })
}

pub(super) fn definition() -> ToolDefinition {
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": PUBLISH, "async": true, "strict": false,
            "description": "Publish an interactive numerical slider in this chat. For a working example, call artifact_catalog() in world_execute. Put the returned marker verbatim in its own ordinary Markdown paragraph. If publishing ultimately fails, explain the actual reason in your reply.",
            "parameters": artifact_catalog::parameters::<PublishArguments>()
        }),
        run: Arc::new(|invocation, cancel, destination| {
            Box::pin(async move {
                tokio::task::spawn_blocking(move || {
                    let publish = || {
                        let args: PublishArguments = serde_json::from_str(&invocation.arguments)?;
                        destination.publish_slider(
                            invocation.task.origin,
                            SliderDefinition { input: args.input },
                            &args.script,
                        )
                    };
                    let (execution, text) = if cancel.is_cancelled() {
                        (TaskExecution::Cancelled, json!({"error": "滑块交付已取消。"}))
                    } else {
                        match publish() {
                            Ok((artifact, initial)) => (TaskExecution::Succeeded, json!({
                                "artifact_id": artifact.id.to_string(), "version": artifact.version,
                                "marker": format!("::artifact[{}]", artifact.id), "initial_result": initial,
                            })),
                            Err(error) => (TaskExecution::Failed, json!({"error": error.to_string()})),
                        }
                    };
                    ToolResult { execution, text: text.to_string(), resources: TaskResources::None, attachments: Vec::new() }
                })
                .await
                .unwrap_or_else(|error| panic!("Slider publication worker failed: {error}"))
            })
        }),
    }
}
