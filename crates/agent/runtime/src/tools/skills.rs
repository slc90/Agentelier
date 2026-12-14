use super::{ToolDefinition, ToolResult, resolve_path};
use agentelier_agent_session_store::{TaskExecution, TaskResources};
use agentelier_agent_skills::{SkillChangeError, SkillDraft, SkillLibrary};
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Delete {
    name: String,
}

pub(super) fn delete_definition(library: &Arc<SkillLibrary>) -> ToolDefinition {
    let library = Arc::clone(library);
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": "skill_delete", "strict": true,
            "description": "Remove a Skill and its resources from the app's shared library. When the user requests deletion and the target is clear, call this tool directly. A Skill reference in the request can identify the target. For a question about deletion, explain the effect. Built-in Skills are read-only.",
            "parameters": {
                "type": "object", "required": ["name"], "additionalProperties": false,
                "properties": {"name": {"type": "string", "description": "The declared name of the Skill the user wants to delete."}}
            }
        }),
        run: Arc::new(move |invocation, cancel, _| {
            let library = Arc::clone(&library);
            Box::pin(async move {
                let arguments: Delete = match serde_json::from_str(&invocation.arguments) {
                    Ok(arguments) => arguments,
                    Err(error) => {
                        return result(Err(SkillChangeError::Rejected(error.to_string())));
                    }
                };
                change(move || {
                    library.delete(&arguments.name, &cancel)?;
                    tracing::info!(name = %arguments.name, "已删除 Skill");
                    Ok(json!({"deleted": arguments.name}))
                })
                .await
            })
        }),
    }
}

pub(super) fn create_definition(library: &Arc<SkillLibrary>) -> ToolDefinition {
    let library = Arc::clone(library);
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": "skill_create", "strict": true,
            "description": "Create a new Skill in the app's shared library when the user asks. Supply its declared name, purpose, full instructions, and any supporting text files.",
            "parameters": {
                "type": "object", "required": ["name", "description", "instructions", "resources"], "additionalProperties": false,
                "properties": {
                    "name": {"type": "string", "description": "Unique Skill name."},
                    "description": {"type": "string", "description": "Which tasks should match this Skill."},
                    "instructions": {"type": "string", "description": "Full Markdown instructions, without YAML front matter."},
                    "resources": {"type": "array", "items": {
                        "type": "object", "required": ["path", "text"], "additionalProperties": false,
                        "properties": {
                            "path": {"type": "string", "description": "Path relative to the Skill directory."},
                            "text": {"type": "string", "description": "File contents written as UTF-8."}
                        }
                    }}
                }
            }
        }),
        run: Arc::new(move |invocation, cancel, _| {
            let library = Arc::clone(&library);
            Box::pin(async move {
                let draft: SkillDraft = match serde_json::from_str(&invocation.arguments) {
                    Ok(draft) => draft,
                    Err(error) => {
                        return result(Err(SkillChangeError::Rejected(error.to_string())));
                    }
                };
                change(move || {
                    let installed = library.create(draft, &cancel)?;
                    tracing::info!(name = %installed.name, directory = %installed.directory.display(), "已创建 Skill");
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
