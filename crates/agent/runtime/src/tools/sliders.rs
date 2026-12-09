use super::{ToolDefinition, ToolResult};
use agentelier_agent_session_store::{
    SliderAppearance, SliderDefinition, SliderInput, TaskExecution, TaskResources,
};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

mod update;
pub(super) use update::definition as update_definition;

const PUBLISH: &str = "deliver_slider";
const SQUARE_EXAMPLE: &str = r#"let squared = (value * value * 100.0).round() / 100.0;
let result = if squared == squared.floor() { squared.to_int().to_string() } else { squared.to_string() };
params.label + "² = " + result"#;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PublishArguments {
    input: SliderInput,
    appearance: SliderAppearance,
    script: String,
}

pub(super) fn definition() -> ToolDefinition {
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": PUBLISH, "async": true, "strict": false,
            "description": "Publish an interactive numerical slider in this chat. Put its returned marker verbatim in its own ordinary Markdown paragraph at the desired spot. The script receives the floating point value and a params map (label, min, max, step, initial) and returns a plain string. Choose all appearance fields explicitly, including an empty ticks list when no ticks are needed. If publishing ultimately fails, explain the actual reason in your reply.",
            "parameters": {
                "type": "object", "required": ["input", "appearance", "script"], "additionalProperties": false,
                "properties": {
                    "input": {
                        "type": "object", "required": ["label", "min", "max", "step", "initial"], "additionalProperties": false,
                        "properties": {
                            "label": {"type": "string", "description": "Label displayed next to the current value."},
                            "min": {"type": "number", "description": "Inclusive lower bound."},
                            "max": {"type": "number", "description": "Inclusive upper bound, greater than min."},
                            "step": {"type": "number", "exclusiveMinimum": 0, "description": "Distance between successive selectable values from either endpoint."},
                            "initial": {"type": "number", "description": "An in-range selectable value used for the first calculation."}
                        }
                    },
                    "appearance": {
                        "type": "object", "additionalProperties": false,
                        "required": ["track_height", "fill_color", "remaining_color", "thumb_size", "thumb_color", "thumb_border_color", "ticks"],
                        "properties": {
                            "track_height": {"type": "number", "exclusiveMinimum": 0, "description": "Track height in logical pixels."},
                            "fill_color": {"type": "string", "description": "Filled track color in #RRGGBB."},
                            "remaining_color": {"type": "string", "description": "Remaining track color in #RRGGBB."},
                            "thumb_size": {"type": "number", "exclusiveMinimum": 0, "description": "Thumb diameter in logical pixels."},
                            "thumb_color": {"type": "string", "description": "Thumb fill in #RRGGBB."},
                            "thumb_border_color": {"type": "string", "description": "Thumb border in #RRGGBB."},
                            "ticks": {"type": "array", "items": {"anyOf": [
                                {"type": "object", "required": ["kind", "value", "label"], "additionalProperties": false, "properties": {
                                    "kind": {"type": "string", "enum": ["major"]}, "value": {"type": "number"}, "label": {"type": "string"}
                                }},
                                {"type": "object", "required": ["kind", "value"], "additionalProperties": false, "properties": {
                                    "kind": {"type": "string", "enum": ["minor"]}, "value": {"type": "number"}
                                }}
                            ]}}
                        }
                    },
                    "script": {"type": "string", "description": format!("Rhai source. Working square example for label a and range 0 through 2: {SQUARE_EXAMPLE}")}
                }
            }
        }),
        run: Arc::new(|invocation, cancel, destination| {
            Box::pin(async move {
                tokio::task::spawn_blocking(move || {
                    let publish = || {
                        let args: PublishArguments = serde_json::from_str(&invocation.arguments)?;
                        destination.publish_slider(
                            invocation.task.origin,
                            SliderDefinition { input: args.input, appearance: args.appearance },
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
