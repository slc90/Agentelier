use super::super::{
    ToolDefinition, ToolResult,
    world::{Dispatch, WorldOperation, send_request},
};
use agentelier_agent_session_store::{
    ArtifactId, SessionId, SliderUpdate, SliderVersion, TaskExecution, TaskResources,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    artifact_id: String,
    session_id: Option<SessionId>,
    expected_version: u32,
    changes: SliderUpdate,
}

pub(crate) fn definition(dispatch: Dispatch) -> ToolDefinition {
    let published = super::definition().declaration;
    let published = &published["parameters"]["properties"];
    let input = optional_fields(&published["input"]);
    let appearance = optional_fields(&published["appearance"]);
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": "update_slider", "async": true, "strict": false,
            "description": "Revise an existing interactive slider in place. Identify it by artifact ID and expected definition version from delivery or slider_value in world_execute. Supply only the properties you want to change. Omitted script and appearance properties carry forward. The app keeps the current effective value if it fits; supply changes.replacement_value when the new definition excludes it. Range changes may require new ticks or a new initial value. The original reply marker automatically shows the confirmed version, so do not emit a duplicate marker.",
            "parameters": {
                "type": "object", "required": ["artifact_id", "expected_version", "changes"], "additionalProperties": false,
                "properties": {
                    "artifact_id": {"type": "string", "description": "The art_... ID inside the original marker."},
                    "session_id": {"type": "string", "description": "Owning session UUID when different from this chat."},
                    "expected_version": {"type": "integer", "minimum": 1},
                    "changes": {"type": "object", "additionalProperties": false, "properties": {
                        "input": input,
                        "appearance": appearance,
                        "script": published["script"],
                        "replacement_value": {"type": "number"}
                    }}
                }
            }
        }),
        run: Arc::new(move |invocation, cancel, _destination| {
            let dispatch = Arc::clone(&dispatch);
            Box::pin(async move {
                let origin = invocation.task.origin;
                let result = async {
                    let arguments: Arguments = serde_json::from_str(&invocation.arguments)
                        .map_err(|error| error.to_string())?;
                    let artifact = arguments.artifact_id.parse::<ArtifactId>()?;
                    let target = SliderVersion {
                        session: arguments.session_id.unwrap_or(origin.session),
                        artifact,
                        version: arguments.expected_version,
                    };
                    send_request(
                        &dispatch,
                        origin,
                        WorldOperation::UpdateSlider {
                            target,
                            update: Box::new(arguments.changes),
                        },
                        &cancel,
                    )
                    .await
                }
                .await;
                let (execution, text) = match result {
                    Ok(result) => (TaskExecution::Succeeded, result),
                    Err(_) if cancel.is_cancelled() => (
                        TaskExecution::Cancelled,
                        json!({"error": "滑块更新已取消。"}),
                    ),
                    Err(error) => (TaskExecution::Failed, json!({"error": error})),
                };
                ToolResult {
                    execution,
                    text: text.to_string(),
                    resources: TaskResources::None,
                    attachments: Vec::new(),
                }
            })
        }),
    }
}

fn optional_fields(schema: &Value) -> Value {
    let mut schema = schema.clone();
    schema
        .as_object_mut()
        .unwrap_or_else(|| panic!("Unexpected slider argument schema"))
        .remove("required");
    schema
}
