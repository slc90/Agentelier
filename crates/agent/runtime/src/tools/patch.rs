use super::{ToolDefinition, ToolResult, working_directory};
use agentelier_agent_session_store::{TaskExecution, TaskResources};
use agentelier_agent_turns::ToolInvocation;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio_util::sync::CancellationToken;

mod parse;
mod prepare;

use prepare::{Prepared, unchanged};

const MAX_ACTIONS: usize = 64;
const MAX_FILE_BYTES: usize = 8 * 1024 * 1024;
const MAX_PREPARED_BYTES: usize = 32 * 1024 * 1024;
const MAX_PATCH_INPUT_BYTES: usize = 1024 * 1024;

pub(super) fn definition() -> ToolDefinition {
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": "apply_patch", "strict": false,
            "description": "Apply a *** Begin Patch / *** End Patch patch. Use *** Add File, *** Update File with @@ context and optional *** Move to, or *** Delete File.",
            "parameters": {
                "type": "object", "required": ["patch"], "additionalProperties": false,
                "properties": {
                    "patch": {"type": "string", "description": "Use absolute file paths when no working directory is set."},
                    "workdir": {"type": "string", "description": "Optional absolute directory, or a path relative to the session directory. Defaults to the session directory when set."}
                }
            }
        }),
        run: Arc::new(|invocation, cancel, _| {
            Box::pin(async move {
                tokio::task::spawn_blocking(move || run(invocation, &cancel))
                    .await
                    .unwrap_or_else(|error| panic!("Patch worker failed: {error}"))
            })
        }),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    patch: String,
    workdir: Option<PathBuf>,
}

#[derive(Serialize)]
struct Change<'a> {
    source: &'a Path,
    target: &'a Path,
    target_written: bool,
    source_removed: bool,
    created_directories: Vec<&'a Path>,
    error: Option<String>,
}

fn run(invocation: ToolInvocation, cancel: &CancellationToken) -> ToolResult {
    let prepared = (|| {
        let arguments: Arguments = serde_json::from_str(&invocation.arguments)
            .map_err(|error| invalid(error.to_string()))?;
        if arguments.patch.len() > MAX_PATCH_INPUT_BYTES {
            return Err(invalid("补丁大于 1 MiB"));
        }
        let directory = working_directory(
            invocation.task.directory.as_deref(),
            arguments.workdir.as_deref(),
        )
        .map_err(invalid)?;
        if let Some(directory) = directory.as_deref()
            && !directory.is_dir()
        {
            return Err(invalid(format!("工作目录不可用：{}", directory.display())));
        }
        prepare::prepare(
            parse::parse(&arguments.patch)?,
            directory.as_deref(),
            cancel,
        )
    })();
    let (execution, text) = match prepared {
        Ok(actions) => {
            let mut changes = Vec::new();
            let mut execution = TaskExecution::Succeeded;
            for action in &actions {
                if cancel.is_cancelled() {
                    execution = TaskExecution::Cancelled;
                    break;
                }
                let mut change = Change {
                    source: &action.source,
                    target: &action.target,
                    target_written: false,
                    source_removed: false,
                    created_directories: Vec::new(),
                    error: None,
                };
                if let Err(error) = apply(action, &mut change) {
                    change.error = Some(error);
                    execution = TaskExecution::Failed;
                }
                changes.push(change);
                if execution == TaskExecution::Failed {
                    break;
                }
            }
            (
                execution,
                json!({
                    "changes": changes,
                    "unattempted": actions.len() - changes.len(),
                    "cancelled": execution == TaskExecution::Cancelled,
                })
                .to_string(),
            )
        }
        Err(error) => (
            if cancel.is_cancelled() {
                TaskExecution::Cancelled
            } else {
                TaskExecution::Failed
            },
            json!({"error": error, "changes": []}).to_string(),
        ),
    };
    ToolResult {
        execution,
        resources: TaskResources::None,
        text,
        attachments: Vec::new(),
    }
}

fn apply<'a>(action: &'a Prepared, change: &mut Change<'a>) -> Result<(), String> {
    verify_source(action)?;
    if let Some(bytes) = &action.new {
        for directory in &action.directories {
            match fs::create_dir(directory) {
                Ok(()) => change.created_directories.push(directory),
                Err(error)
                    if error.kind() == io::ErrorKind::AlreadyExists && directory.is_dir() => {}
                Err(error) => return Err(invalid(error.to_string())),
            }
        }
        let parent = action
            .target
            .parent()
            .unwrap_or_else(|| panic!("Prepared patch target has no parent"));
        let mut temporary =
            tempfile::NamedTempFile::new_in(parent).map_err(|error| invalid(error.to_string()))?;
        temporary
            .write_all(bytes)
            .and_then(|()| temporary.as_file().sync_all())
            .map_err(|error| invalid(error.to_string()))?;
        verify_source(action)?;
        if action.old.is_some() && action.source == action.target {
            temporary.persist(&action.target)
        } else {
            temporary.persist_noclobber(&action.target)
        }
        .map_err(|error| invalid(error.to_string()))?;
        change.target_written = true;
    }
    if action.new.is_none() || action.source != action.target {
        verify_source(action)?;
        fs::remove_file(&action.source).map_err(|error| invalid(error.to_string()))?;
        change.source_removed = true;
    }
    Ok(())
}

fn verify_source(action: &Prepared) -> Result<(), String> {
    if let Some(old) = &action.old
        && !unchanged(&action.source, old)?
    {
        return Err(invalid("源文件在补丁准备后已改变"));
    }
    Ok(())
}

fn invalid(message: impl Into<String>) -> String {
    message.into()
}
