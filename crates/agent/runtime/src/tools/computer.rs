use super::{ToolDefinition, ToolResult};
use agentelier_agent_desktop::{Automation, DesktopError, DesktopResult, InputState, Windows};
use agentelier_agent_session_store::{
    SessionId, TaskExecution, TaskId, TaskOrigin, TaskResources, TurnId,
};
use rhai::{AST, Dynamic, Engine, Scope};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, atomic::AtomicUsize},
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

mod capture;
mod doodle;
mod keyboard;
mod mouse;
mod native;
mod uia;
mod visual;

pub(super) use agentelier_agent_context::COMPUTER_TOOL as NAME;
mod help;
use help::MANUAL;
const EXECUTION_LIMIT: Duration = Duration::from_secs(30);
const OUTPUT_LIMIT: usize = 16 * 1024;
const TRUNCATION: &str = "\n[Output truncated]";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    script: String,
}

#[derive(Default)]
pub(super) struct DesktopAccess {
    pub(super) doodles: agentelier_agent_desktop::doodle::Doodles,
    voice_enabled: bool,
    acquired: Mutex<Option<Instant>>,
    inputs: Mutex<InputState>,
}

impl DesktopAccess {
    pub(super) fn new(voice_enabled: bool) -> Self {
        Self {
            voice_enabled,
            ..Self::default()
        }
    }

    fn acquired_at(&self) -> MutexGuard<'_, Option<Instant>> {
        self.acquired
            .lock()
            .unwrap_or_else(|_| panic!("Desktop permit lock was poisoned"))
    }

    pub(super) fn try_acquire(self: Arc<Self>) -> Option<DesktopPermit> {
        let mut acquired_at = self.acquired_at();
        if acquired_at.is_some() {
            return None;
        }
        *acquired_at = Some(Instant::now());
        drop(acquired_at);
        Some(DesktopPermit(self))
    }

    fn deadline(&self) -> Instant {
        self.acquired_at()
            .unwrap_or_else(|| panic!("Computer Use started without the desktop permit"))
            + EXECUTION_LIMIT
    }

    fn inputs(&self) -> MutexGuard<'_, InputState> {
        self.inputs
            .lock()
            .unwrap_or_else(|_| panic!("Desktop input state was poisoned"))
    }
}

pub(super) struct DesktopPermit(Arc<DesktopAccess>);

impl Drop for DesktopPermit {
    fn drop(&mut self) {
        assert!(
            self.0.acquired_at().take().is_some(),
            "Desktop permit was already released"
        );
    }
}

pub(super) fn busy() -> ToolResult {
    ExecutionOutput::default().finish(
        TaskExecution::Failed,
        Some("computer_busy: The desktop is in use. This script did not run. Make a new call after the desktop is free."),
    )
}

#[derive(Default)]
pub(super) struct SessionEnvironments(Mutex<HashMap<SessionId, Arc<Mutex<Interpreter>>>>);

impl SessionEnvironments {
    fn entries(&self) -> MutexGuard<'_, HashMap<SessionId, Arc<Mutex<Interpreter>>>> {
        self.0
            .lock()
            .unwrap_or_else(|_| panic!("Computer Use session registry was poisoned"))
    }

    fn environment(&self, id: SessionId) -> Arc<Mutex<Interpreter>> {
        Arc::clone(self.entries().entry(id).or_default())
    }

    pub(super) fn forget(&self, id: SessionId) {
        let environment = self.entries().remove(&id);
        drop(environment);
    }

    pub(super) fn finish_capture(&self, origin: &TaskOrigin, saved: bool) {
        let environment = self
            .entries()
            .get(&origin.session)
            .cloned()
            .unwrap_or_else(|| panic!("Computer Use session disappeared before saving its image"));
        let interpreter = environment
            .lock()
            .unwrap_or_else(|_| panic!("Computer Use interpreter was poisoned"));
        let mut desktop = interpreter
            .desktop
            .lock()
            .unwrap_or_else(|_| panic!("Computer Use desktop state was poisoned"));
        let (task, geometry) = desktop
            .pending_capture
            .take()
            .unwrap_or_else(|| panic!("Computer Use screenshot has no matching geometry"));
        assert_eq!(
            task, origin.task,
            "Computer Use screenshot belongs to another task"
        );
        if saved {
            desktop.last_capture = Some((origin.turn, geometry));
        }
    }
    pub(super) fn cue_rectangle(
        &self,
        access: &Arc<DesktopAccess>,
        source: agentelier_agent_desktop::doodle::Source,
        rect: [i32; 4],
    ) -> DesktopResult<()> {
        let _permit = Arc::clone(access)
            .try_acquire()
            .ok_or_else(|| DesktopError::new("computer_busy", "The desktop is in use."))?;
        let missing = || {
            DesktopError::new(
                "screenshot_unavailable",
                "Capture the target in this turn before using screen_rect.",
            )
        };
        let environment = self
            .entries()
            .get(&source.session)
            .cloned()
            .ok_or_else(missing)?;
        let interpreter = environment
            .lock()
            .unwrap_or_else(|_| panic!("Computer Use interpreter was poisoned"));
        let desktop = interpreter
            .desktop
            .lock()
            .unwrap_or_else(|_| panic!("Computer Use desktop state was poisoned"));
        let (_, geometry) = desktop
            .last_capture
            .as_ref()
            .filter(|(turn, _)| *turn == source.turn)
            .ok_or_else(missing)?;
        let mark = geometry.speech_mark(&desktop.windows, rect)?;
        access.doodles.show(source, mark)
    }
}

#[derive(Default)]
struct SessionDesktop {
    windows: Windows,
    automation: Option<Automation>,
    last_capture: Option<(TurnId, capture::Geometry)>,
    pending_capture: Option<(TaskId, capture::Geometry)>,
}

pub(super) fn definition(
    environments: &Arc<SessionEnvironments>,
    desktop: &Arc<DesktopAccess>,
) -> ToolDefinition {
    let environments = Arc::clone(environments);
    let desktop = Arc::clone(desktop);
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": NAME, "strict": true,
            "description": concat!(
                "Windows Rhai (30s, locals persist). Prefer built-in UI Automation for reading and operating controls. Avoid activation and explicit focus unless required. Use built-in screenshots and input when UIA is insufficient or visual inspection is needed. ",
                "windows() gives id,title,bounds,foreground. Capture via capture_window(\"Lumi\"), capture_window(id), capture_region(x,y,w,h) or capture_desktop(). Only last capture attached. ",
                "Map screenshot pixels via screen_at(x,y) or window_at(id,x,y). Doodle in physical pixels with doodle(#{rect:[x,y,w,h]}). Verify foreground and focus before input. ",
                "Start with uia_window_root(id).data.ref and uia_find_all(root, #{summary:true}). computer_help(topic) for uia, controls, events, visual, capture, doodle, input or limits."
            ),
            "parameters": {
                "type": "object", "required": ["script"], "additionalProperties": false,
                "properties": {"script": {"type": "string"}}
            }
        }),
        run: Arc::new(move |invocation, cancel, destination| {
            let deadline = desktop.deadline();
            let environments = Arc::clone(&environments);
            let image_input = destination.supports_image_input();
            let access = Arc::clone(&desktop);
            Box::pin(async move {
                tokio::task::spawn_blocking(move || {
                    if let Err(error) = access.inputs().release_all() {
                        return ExecutionOutput::default().finish(
                            TaskExecution::Failed,
                            Some(&format!("{}: {}", error.code, error.message)),
                        );
                    }
                    let arguments: Arguments = match serde_json::from_str(&invocation.arguments) {
                        Ok(arguments) => arguments,
                        Err(error) => {
                            return ExecutionOutput::default().finish(
                                TaskExecution::Failed,
                                Some(&format!("Invalid computer_execute arguments: {error}")),
                            );
                        }
                    };
                    let origin = invocation.task.origin;
                    environments
                        .environment(origin.session)
                        .lock()
                        .unwrap_or_else(|_| panic!("Computer Use interpreter was poisoned"))
                        .execute(
                            &arguments.script,
                            cancel,
                            deadline,
                            image_input,
                            origin,
                            access,
                        )
                })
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
    desktop: Arc<Mutex<SessionDesktop>>,
    origin: TaskOrigin,
    access: Arc<DesktopAccess>,
    native_steps: AtomicUsize,
    frame: Mutex<Option<capture::Frame>>,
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

    fn ensure_running(&self) -> DesktopResult<()> {
        match self.interruption() {
            Some((_, reason)) => Err(DesktopError::new("execution_interrupted", reason)),
            None => Ok(()),
        }
    }

    fn pause(&self, duration: Duration) -> DesktopResult<()> {
        self.ensure_running()?;
        let now = Instant::now();
        let until = now + duration.min(self.deadline.saturating_duration_since(now));
        tokio::runtime::Handle::current().block_on(async {
            tokio::select! {
                () = self.cancel.cancelled() => {}
                () = tokio::time::sleep_until(until.into()) => {}
            }
        });
        self.ensure_running()
    }

    fn output(&self) -> MutexGuard<'_, ExecutionOutput> {
        self.output
            .lock()
            .unwrap_or_else(|_| panic!("Computer Use output lock was poisoned"))
    }

    fn frame(&self) -> MutexGuard<'_, Option<capture::Frame>> {
        self.frame
            .lock()
            .unwrap_or_else(|_| panic!("Computer Use screenshot lock was poisoned"))
    }

    fn desktop(&self) -> MutexGuard<'_, SessionDesktop> {
        self.desktop
            .lock()
            .unwrap_or_else(|_| panic!("Computer Use desktop state was poisoned"))
    }

    fn automation<T>(
        &self,
        work: impl FnOnce(&Automation, &Windows) -> DesktopResult<T>,
    ) -> DesktopResult<T> {
        let mut desktop = self.desktop();
        let SessionDesktop {
            automation,
            windows,
            ..
        } = &mut *desktop;
        if automation.is_none() {
            *automation = Some(Automation::start(self.origin.session)?);
        }
        let automation = automation
            .as_ref()
            .unwrap_or_else(|| panic!("UI Automation client was not initialized"));
        work(automation, windows)
    }

    fn finish(
        &self,
        mut execution: TaskExecution,
        error: Option<&str>,
        image_input: bool,
    ) -> ToolResult {
        let mut error = error.map(str::to_owned);
        if let Err(failure) = self.access.inputs().release_all() {
            let summary = error.get_or_insert_with(String::new);
            if !summary.is_empty() {
                summary.push('\n');
            }
            summary.push_str(&format!("{}: {}", failure.code, failure.message));
            execution = TaskExecution::Failed;
        }
        let output = std::mem::take(&mut *self.output());
        let Some(frame) = self.frame().take() else {
            return output.finish(execution, error.as_deref());
        };
        let mut summary = frame.description(image_input);
        if let Some(error) = error {
            summary.push('\n');
            summary.push_str(&error);
        }
        let mut result = output.finish(execution, Some(&summary));
        if image_input {
            let previous = self
                .desktop()
                .pending_capture
                .replace((self.origin.task, frame.geometry));
            assert!(
                previous.is_none(),
                "Computer Use has an unfinished screenshot delivery"
            );
            result.attachments.push(frame.attachment);
        }
        result
    }
}

struct Interpreter {
    engine: Engine,
    scope: Scope<'static>,
    functions: AST,
    desktop: Arc<Mutex<SessionDesktop>>,
}

impl Default for Interpreter {
    fn default() -> Self {
        let mut engine = Engine::new();
        engine.on_debug(|_, _, _| {});
        engine.register_fn("computer_help", || {
            MANUAL.iter().map(|(_, text)| *text).collect::<String>()
        });
        engine.register_fn(
            "computer_help",
            |topic: rhai::ImmutableString| -> native::ScriptResult<&'static str> {
                MANUAL
                    .iter()
                    .find(|(name, _)| *name == topic.as_str())
                    .map(|(_, text)| *text)
                    .ok_or_else(|| {
                        "请选择 capture、doodle、input、uia、controls、events、visual 或 limits。"
                            .into()
                    })
            },
        );
        native::register(&mut engine);
        doodle::register(&mut engine);
        mouse::register(&mut engine);
        keyboard::register(&mut engine);
        uia::register(&mut engine);
        visual::register(&mut engine);
        Self {
            engine,
            scope: Scope::new(),
            functions: AST::empty(),
            desktop: Arc::default(),
        }
    }
}

impl Interpreter {
    fn execute(
        &mut self,
        script: &str,
        cancel: CancellationToken,
        deadline: Instant,
        image_input: bool,
        origin: TaskOrigin,
        access: Arc<DesktopAccess>,
    ) -> ToolResult {
        let run = Arc::new(Execution {
            cancel,
            deadline,
            output: Mutex::default(),
            desktop: Arc::clone(&self.desktop),
            origin,
            access,
            native_steps: AtomicUsize::new(0),
            frame: Mutex::default(),
        });
        self.engine.set_default_tag(Dynamic::from(Arc::clone(&run)));
        let printing = Arc::clone(&run);
        self.engine.on_print(move |text| printing.print(text));
        let stopping = Arc::clone(&run);
        self.engine
            .on_progress(move |_| stopping.interruption().map(|_| Dynamic::UNIT));
        let evaluated = self.evaluate(script, &run);
        self.engine
            .set_default_tag(Dynamic::UNIT)
            .on_print(|_| {})
            .on_progress(|_| None);
        if let Some((status, reason)) = run.interruption() {
            run.access.doodles.clear(Some(run.origin.session));
            return run.finish(status, Some(reason), image_input);
        }
        match evaluated {
            Ok((value, ast)) => {
                if !value.is_unit() {
                    run.print(&value.to_string());
                }
                let result = run.finish(TaskExecution::Succeeded, None, image_input);
                if result.execution == TaskExecution::Succeeded {
                    self.functions = ast.clone_functions_only();
                }
                result
            }
            Err(error) => run.finish(TaskExecution::Failed, Some(&error), image_input),
        }
    }

    fn evaluate(&mut self, script: &str, run: &Execution) -> Result<(Dynamic, AST), String> {
        let script = self
            .engine
            .compile_with_scope(&self.scope, script)
            .map_err(|error| format!("Rhai syntax error: {error}"))?;
        if let Some((_, reason)) = run.interruption() {
            return Err(reason.to_owned());
        }
        let ast = self.functions.merge(&script);
        let value = self
            .engine
            .eval_ast_with_scope::<Dynamic>(&mut self.scope, &ast)
            .map_err(|error| format!("Rhai execution error: {error}"))?;
        Ok((value, ast))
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
        let clean = super::tool_redaction::redacted(text);
        let text = clean.as_deref().unwrap_or(text);
        self.text.push_str(prefix(text, available));
        self.truncated = text.len() > available || self.text.len() > OUTPUT_LIMIT;
    }

    fn finish(mut self, execution: TaskExecution, error: Option<&str>) -> ToolResult {
        let error = error.unwrap_or_default();
        let clean = super::tool_redaction::redacted(error);
        let error = clean.as_deref().unwrap_or(error);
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
