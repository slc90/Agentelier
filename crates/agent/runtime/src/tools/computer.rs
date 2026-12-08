use super::{ToolDefinition, ToolResult};
use agentelier_agent_session_store::{TaskExecution, TaskResources};
use rhai::{Dynamic, Engine, Scope};
use serde::Deserialize;
use serde_json::json;
use std::{
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

const EXECUTION_LIMIT: Duration = Duration::from_secs(30);
const OUTPUT_LIMIT: usize = 16 * 1024;
const TRUNCATION: &str = "\n[Output truncated]";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    script: String,
}

pub(super) fn definition() -> ToolDefinition {
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": "computer_execute", "strict": true,
            "description": "Run a Rhai script and receive its print lines followed by its non-unit return value. Use print(value) for intermediate output. An execution error includes its reason. The script has 30 seconds and the text result is limited to 16 KiB.",
            "parameters": {
                "type": "object", "required": ["script"], "additionalProperties": false,
                "properties": {"script": {"type": "string"}}
            }
        }),
        run: Arc::new(|invocation, cancel, _| {
            let deadline = Instant::now() + EXECUTION_LIMIT;
            Box::pin(async move {
                let arguments: Arguments = match serde_json::from_str(&invocation.arguments) {
                    Ok(arguments) => arguments,
                    Err(error) => {
                        return ExecutionOutput::default().finish(
                            TaskExecution::Failed,
                            Some(&format!("Invalid computer_execute arguments: {error}")),
                        );
                    }
                };
                tokio::task::spawn_blocking(move || execute(&arguments.script, cancel, deadline))
                    .await
                    .unwrap_or_else(|error| panic!("Computer Use worker failed: {error}"))
            })
        }),
    }
}

struct Execution {
    cancel: CancellationToken,
    deadline: Instant,
    output: Mutex<ExecutionOutput>,
}

impl Execution {
    fn interruption(&self) -> Option<(TaskExecution, &'static str)> {
        if self.cancel.is_cancelled() {
            Some((TaskExecution::Cancelled, "Computer Use was cancelled."))
        } else if Instant::now() >= self.deadline {
            Some((
                TaskExecution::TimedOut,
                "Computer Use exceeded its 30-second execution limit.",
            ))
        } else {
            None
        }
    }

    fn print(&self, text: &str) {
        self.output().line(text);
    }

    fn output(&self) -> MutexGuard<'_, ExecutionOutput> {
        self.output
            .lock()
            .unwrap_or_else(|_| panic!("Computer Use output lock was poisoned"))
    }
}

fn execute(script: &str, cancel: CancellationToken, deadline: Instant) -> ToolResult {
    let run = Arc::new(Execution {
        cancel,
        deadline,
        output: Mutex::default(),
    });
    let mut engine = Engine::new();
    engine.set_default_tag(Dynamic::from(Arc::clone(&run)));
    let printing = Arc::clone(&run);
    engine.on_print(move |text| printing.print(text));
    engine.on_debug(|_, _, _| {});
    let stopping = Arc::clone(&run);
    engine.on_progress(move |_| stopping.interruption().map(|_| Dynamic::UNIT));
    let mut scope = Scope::new();
    let evaluated = engine
        .compile(script)
        .map_err(|error| format!("Rhai syntax error: {error}"))
        .and_then(|ast| {
            if let Some((_, reason)) = run.interruption() {
                return Err(reason.to_owned());
            }
            engine
                .eval_ast_with_scope::<Dynamic>(&mut scope, &ast)
                .map_err(|error| format!("Rhai execution error: {error}"))
        });
    engine.set_default_tag(Dynamic::UNIT);
    let mut output = std::mem::take(&mut *run.output());
    if let Some((status, reason)) = run.interruption() {
        return output.finish(status, Some(reason));
    }
    match evaluated {
        Ok(value) => {
            if !value.is_unit() {
                output.line(&value.to_string());
            }
            output.finish(TaskExecution::Succeeded, None)
        }
        Err(error) => output.finish(TaskExecution::Failed, Some(&error)),
    }
}

#[derive(Default)]
struct ExecutionOutput {
    text: String,
    has_line: bool,
    truncated: bool,
}

impl ExecutionOutput {
    fn line(&mut self, text: &str) {
        if self.truncated {
            return;
        }
        if self.has_line {
            self.text.push('\n');
        }
        self.has_line = true;
        let available = OUTPUT_LIMIT.saturating_sub(self.text.len());
        self.text.push_str(prefix(text, available));
        self.truncated = text.len() > available || self.text.len() > OUTPUT_LIMIT;
    }

    fn finish(mut self, execution: TaskExecution, error: Option<&str>) -> ToolResult {
        let error = error.unwrap_or_default();
        let separator = if self.has_line && !error.is_empty() {
            "\n"
        } else {
            ""
        };
        if self.truncated || self.text.len() + separator.len() + error.len() > OUTPUT_LIMIT {
            let capacity = OUTPUT_LIMIT - TRUNCATION.len();
            let error = prefix(error, capacity);
            let space = capacity.saturating_sub(error.len() + separator.len());
            self.text.truncate(self.text.floor_char_boundary(space));
            if !self.text.is_empty() {
                self.text.push_str(separator);
            }
            self.text.push_str(error);
            self.text.push_str(TRUNCATION);
        } else {
            self.text.push_str(separator);
            self.text.push_str(error);
        }
        ToolResult {
            execution,
            resources: TaskResources::None,
            text: self.text,
            attachments: Vec::new(),
        }
    }
}

fn prefix(text: &str, limit: usize) -> &str {
    &text[..text.floor_char_boundary(limit)]
}
