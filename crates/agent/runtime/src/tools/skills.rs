use super::{ToolDefinition, ToolResult, resolve_path};
use crate::skills::library::{SkillChangeError, SkillLibrary};
use agentelier_agent_session_store::{TaskExecution, TaskResources};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Import {
    source: PathBuf,
}

pub(super) fn import_definition(library: &Arc<SkillLibrary>) -> ToolDefinition {
    let library = Arc::clone(library);
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": "skill_import", "strict": true,
            "description": "Install an unpacked local Skill when the user requests import. Supply the directory containing SKILL.md. The complete directory is copied into the app's shared Skills library.",
            "parameters": {
                "type": "object", "required": ["source"], "additionalProperties": false,
                "properties": {"source": {"type": "string", "description": "Absolute directory or path relative to the session directory."}}
            }
        }),
        run: Arc::new(move |invocation, cancel, destination| {
            let library = Arc::clone(&library);
            Box::pin(async move {
                let arguments: Import = match serde_json::from_str(&invocation.arguments) {
                    Ok(arguments) => arguments,
                    Err(error) => {
                        return result(Err(SkillChangeError::Rejected(error.to_string())));
                    }
                };
                let session = destination.snapshot();
                let Some(source) = resolve_path(session.directory.as_deref(), &arguments.source)
                else {
                    return result(Err(SkillChangeError::Rejected(
                        "Skill 来源必须是绝对路径，或相对于会话工作目录".to_owned(),
                    )));
                };
                change(move || {
                    let installed = library.import(&source, &cancel)?;
                    tracing::info!(name = %installed.name, source = %source.display(),
                        directory = %installed.directory.display(), "已导入 Skill");
                    Ok(json!({"name": installed.name, "description": installed.description, "directory": installed.directory}))
                }).await
            })
        }),
    }
}

async fn change(
    operation: impl FnOnce() -> Result<Value, SkillChangeError> + Send + 'static,
) -> ToolResult {
    let output = tokio::task::spawn_blocking(operation)
        .await
        .unwrap_or_else(|error| panic!("Native Skill operation failed to run: {error}"));
    result(output)
}

fn result(output: Result<Value, SkillChangeError>) -> ToolResult {
    let (execution, value) = match output {
        Ok(value) => (TaskExecution::Succeeded, value),
        Err(error) => {
            let execution = match error {
                SkillChangeError::Cancelled => TaskExecution::Cancelled,
                SkillChangeError::Rejected(_) => TaskExecution::Failed,
            };
            (execution, json!({"error": error.to_string()}))
        }
    };
    ToolResult {
        execution,
        text: value.to_string(),
        resources: TaskResources::None,
        attachments: Vec::new(),
    }
}
