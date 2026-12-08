use super::{ToolDefinition, ToolResult};
use agentelier_agent_desktop::{Automation, DesktopError, DesktopResult, InputState, Windows};
use agentelier_agent_session_store::{
    SessionId, TaskExecution, TaskId, TaskOrigin, TaskResources, ToolAttachment,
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
mod keyboard;
mod mouse;
mod native;
mod uia;

pub(super) const NAME: &str = "computer_execute";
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
    acquired: Mutex<Option<Instant>>,
    inputs: Mutex<InputState>,
}

impl DesktopAccess {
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
            desktop.last_capture = Some(geometry);
        }
    }
}

#[derive(Default)]
struct SessionDesktop {
    windows: Windows,
    automation: Option<Automation>,
    last_capture: Option<capture::Geometry>,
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
                "Run a Rhai script and receive its print lines followed by its non-unit return value. Use print(value) for intermediate output. ",
                "Variables and successfully defined functions are available to later calls in the same running chat. ",
                "windows() returns top-level application windows with id, title, bounds {x,y,width,height} in physical pixels, foreground and minimized. ",
                "activate(id) requests foreground for an available, visible and unminimized window and returns whether it is actually foreground. ",
                "capture_desktop() captures the virtual desktop in native physical pixels and returns width, height, area, monitors and the native action number. ",
                "capture_window(id) captures the visible screen region of a window, including occlusion, without activating it. It also returns window_id and complete window_bounds. ",
                "screen_at(x, y) converts zero-based pixel indices in the last delivered screenshot to physical screen coordinates. ",
                "window_at(id, x, y) converts the same pixel into the specified window's full bounds. A stale screenshot requires a new capture. ",
                "mouse_position() and mouse_move(x, y) use physical screen pixels. mouse_move(id, x, y) uses the window's full local bounds. ",
                "mouse_down(button), mouse_up(button), click(button) and double_click(button) accept left, middle or right. Down/up return whether an input was sent. ",
                "scroll(horizontal, vertical) takes Windows wheel deltas (120 per notch), positive right and up. Held inputs are released before the call ends. ",
                "drag(button, x1, y1, x2, y2) moves between two screen points while holding one button. drag(id, button, x1, y1, x2, y2) uses window-local points. ",
                "drag_path(button, points, interval_ms) holds a button through all [[x,y], ...] screen points in order. An initial id argument uses window-local points. ",
                "key_down(key), key_up(key), key_press(key), key_combo([key, ...]) and type_text(text) target the actual foreground application. ",
                "Use key names such as Ctrl, Shift, Alt, Left, Enter, A, 0 and F1. Use type_text for Unicode. Combinations press in order and release in reverse. ",
                "uia_desktop_root() and uia_window_root(id) return data.ref. uia_tree(ref) reads the control view. ",
                "uia_tree(ref, #{view: \"raw\" | \"control\" | \"content\", depth: 2, limit: 24, cursor: previous_next}) returns data.nodes and data.next. UIA results have ok, data or error. ",
                "uia_find(scope_ref, #{name, automation_id, control_type, class_name, view}) combines given properties as exact filters and returns the unique node with data.ref. control_type accepts a canonical name such as Edit, a localized name, or a numeric type ID. uia_properties(ref) reads current properties and supported patterns. ",
                "uia_list(ref, #{action: \"invoke\" | \"expand\" | \"collapse\" | \"expand_state\" | \"scroll\" | \"scroll_state\" | \"scroll_into_view\" | \"find_item\" | \"realize\" | \"select\" | \"is_selected\" | \"selection\"}) uses the matching UIA Pattern. scroll takes horizontal and vertical amounts: none, small_increment, small_decrement, large_increment, large_decrement. find_item takes name and returns data.ref and data.virtualized. selection returns data.items. Read current state after an action is accepted. ",
                "uia_value(ref, #{action: \"get\"}) returns data.value and data.read_only. With #{action: \"set\", value: text} it sets the entire writable Value. ",
                "uia_text(ref, #{action: \"document\" | \"find\" | \"read\" | \"select\" | \"selection\"}) uses Text ranges. document and find return data.ref and data.text; find takes text and optional backward and ignore_case. read and select take range from the same control. selection returns data.ranges containing selected text. Text reads accept max_chars (default 4096, -1 for all). To edit via keyboard, explicitly confirm the foreground and focus before sending keys. ",
                "uia_table(ref, #{action: \"size\" | \"cell\" | \"row_headers\" | \"column_headers\"}) queries Grid or Table. size returns data.rows and data.columns; cell takes zero-based row and column and returns data.cell with its ref, properties, and patterns. Header queries return data.headers, an empty array when no headers are exposed by a supported Table Pattern. ",
                "uia_window(ref, #{action: \"state\" | \"set_state\" | \"transform_state\" | \"move\" | \"resize\" | \"close\"}) uses Window or Transform. set_state takes state: normal, maximized, or minimized. move takes x and y (physical screen coordinates). resize takes positive width and height in physical pixels. Read state or re-enumerate windows after an accepted action. ",
                "uia_subscribe(scope_ref, #{kind: \"structure\" | \"property\" | \"focus\" | \"selection\"}) returns data.id for continued notifications within this session. property takes a properties array of UIA property IDs or name, automation_id, class_name, control_type, enabled, offscreen, focused, bounds, value, selected, or expand_state. uia_events(id) drains data.events and reports data.dropped since the last read. Event sender and affected runtime IDs identify notifications; use live UIA queries to confirm current state. uia_unsubscribe(id) ends observation. ",
                "uia_wait(scope_ref, #{condition: \"appears\", query: find_filters}) waits for a unique match and returns data.node. For disappears pass target with the previously observed control ref. For property pass target and state: #{property: name, value: expected}; use name, value, enabled, offscreen, focused, or selected. All waits use the remaining execution deadline and confirm conditions by live reads. ",
                "uia_snapshot(scope_ref, #{view, depth, limit}) prefetches control attributes and returns source snapshot with data.id, data.generation, data.nodes, data.next and data.refresh. uia_snapshot_page(id, #{limit, cursor: previous_next}) refreshes any reported changes before paging. Omit the cursor for the first page or after uia_snapshot_stale. Pass rebuild: true for a fresh traversal without a cursor. Use live queries for current control state before an action. ",
                "Only the last successful capture of this call is attached, including on script error or timeout, if this model accepts images. ",
                "Catch desktop errors with try/catch to read code and message. The script has 30 seconds from desktop acquisition and 16 KiB of text output. ",
                "If the desktop is busy the script does not run and a new call is needed."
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
            result.attachments.push(ToolAttachment {
                mime: "image/png".to_owned(),
                bytes: frame.png,
            });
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
        native::register(&mut engine);
        mouse::register(&mut engine);
        keyboard::register(&mut engine);
        uia::register(&mut engine);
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
