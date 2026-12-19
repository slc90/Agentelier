use agentelier_agent_codex_client::CodexClient;
use agentelier_agent_mcp::McpServers;
use agentelier_agent_memory::Memory;
use agentelier_agent_models::{ChatChannel, GPT_6_3_ASTRA};
use agentelier_agent_session_store::{
    SessionId, TaskExecution, TaskId, TaskOrigin, TaskResources, ToolAttachment, ToolCompletion,
    tool_redaction,
};
use agentelier_agent_skills::SkillLibrary;
use agentelier_agent_turns::{ToolDeclarations, ToolDestination, ToolInvocation};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard, Weak},
    time::Instant,
};
use tokio::{
    sync::{Notify, OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock, oneshot},
    task::JoinSet,
};
use tokio_util::sync::CancellationToken;

const MAX_SPEECH_PARTS: usize = 12;

mod artifact_catalog;
mod artifacts;
mod catalog;
mod clock;
mod collaboration;
mod companion;
use crate::worker::companion::Command as CompanionCommand;
pub(crate) use speech::{companion_utterance, valid_companion_wording};
mod progress;
pub(crate) use collaboration::SessionTools;
mod computer;
mod control;
mod drawing;
mod image_edit;
mod mcp;
mod media;
mod memory;
mod patch;
mod process;
mod questions;
pub use questions::PendingQuestion;
mod reply_artifacts;
mod skills;
mod sliders;
pub(crate) mod space;
mod speech;
pub use speech::speech_receipts;
#[cfg(feature = "brp")]
pub(crate) use speech::voice_preview;
#[cfg(feature = "brp")]
pub use speech::voice_reading;
mod view_image;
pub(crate) mod world;

fn resolve_path(base: Option<&Path>, path: &Path) -> Option<PathBuf> {
    let resolved = base.map_or_else(|| path.to_owned(), |base| base.join(path));
    resolved.is_absolute().then_some(resolved)
}

fn media_path(root: &Path, base: Option<&Path>, path: &Path) -> Result<PathBuf, String> {
    if let Ok(relative) = path.strip_prefix("data/lumi_space") {
        let name = relative
            .strip_prefix(crate::space::COLLECTION)
            .ok()
            .and_then(Path::to_str)
            .ok_or("只能按收藏路径访问 data/lumi_space/collection/ 内的资料。")?;
        return crate::space::resolve(root, name).map_err(|error| error.to_string());
    }
    resolve_path(base, path)
        .ok_or_else(|| "请提供绝对路径、会话工作目录下的路径或完整收藏路径。".to_owned())
}

fn working_directory(
    session: Option<&Path>,
    workdir: Option<&Path>,
) -> Result<Option<PathBuf>, &'static str> {
    match workdir {
        Some(path) => resolve_path(session, path)
            .map(Some)
            .ok_or("workdir 必须是绝对路径，或相对于会话工作目录的路径"),
        None => Ok(session.map(Path::to_owned)),
    }
}

type ToolFuture = Pin<Box<dyn Future<Output = ToolResult>>>;
type Handler =
    dyn Fn(ToolInvocation, CancellationToken, ToolDestination) -> ToolFuture + Send + Sync;

struct ToolDefinition {
    declaration: Value,
    run: Arc<Handler>,
}

struct ToolResult {
    execution: TaskExecution,
    resources: TaskResources,
    text: String,
    attachments: Vec<ToolAttachment>,
}

enum Admission {
    Independent,
    Control,
    Shared(Arc<RwLock<()>>),
    Exclusive(Arc<RwLock<()>>),
    Desktop(Arc<computer::DesktopAccess>),
}

enum Permit {
    Independent,
    Shared { _guard: OwnedRwLockReadGuard<()> },
    Exclusive { _guard: OwnedRwLockWriteGuard<()> },
    Desktop { _guard: computer::DesktopPermit },
}

#[derive(Clone, PartialEq, Eq)]
pub enum BackgroundOutcome {
    Completed,
    Failed(String),
    Stopped,
    Unconfirmed,
}

pub enum BackgroundUpdate {
    Started {
        origin: TaskOrigin,
        name: String,
        command: Option<String>,
        intent: Option<String>,
        at: Instant,
    },
    Finished {
        task: TaskId,
        outcome: BackgroundOutcome,
        at: Instant,
    },
}

type BackgroundSink = Arc<dyn Fn(BackgroundUpdate) + Send + Sync>;

fn exit_failure(code: Option<i32>) -> String {
    match code {
        Some(code) => format!("命令异常退出（退出码 {code}）。"),
        None => "无法读取进程退出状态。".to_owned(),
    }
}

fn failure_summary(text: &str) -> String {
    #[derive(serde::Deserialize)]
    struct Failure {
        error: Option<String>,
        exit_code: Option<i32>,
    }
    if let Ok(failure) = serde_json::from_str::<Failure>(text) {
        if failure.exit_code.is_some() {
            return exit_failure(failure.exit_code);
        }
        if let Some(error) = failure.error {
            let reason = error
                .trim()
                .split(['\n', '\r', '：', '\u{2028}', '\u{2029}'])
                .next()
                .unwrap_or_default();
            if !reason.is_empty() && !reason.contains(['/', '\\', '`', '{', '=']) {
                return reason.to_owned();
            }
        }
    }
    "工具未能完成操作，详情见工作记录。".to_owned()
}

#[derive(Default, PartialEq, Eq)]
pub struct ToolActivity {
    pub questions: HashMap<SessionId, Arc<PendingQuestion>>,
    pub busy_sessions: HashSet<SessionId>,
    pub using_tools: HashMap<SessionId, HashSet<TaskId>>,
    pub detached: HashSet<TaskId>,
}

impl ToolActivity {
    fn record(&mut self, origin: &TaskOrigin) {
        self.busy_sessions.insert(origin.session);
        self.using_tools
            .entry(origin.session)
            .or_default()
            .insert(origin.task);
    }
}

#[derive(Clone)]
struct RunningTool {
    origin: TaskOrigin,
    quiet: bool,
    cancel: CancellationToken,
    done: CancellationToken,
}

#[derive(Default)]
struct ActiveTools(Mutex<HashMap<TaskId, RunningTool>>);

impl ActiveTools {
    fn entries(&self) -> MutexGuard<'_, HashMap<TaskId, RunningTool>> {
        self.0
            .lock()
            .unwrap_or_else(|_| panic!("Active tool registry lock was poisoned"))
    }

    fn get(&self, origin: &TaskOrigin) -> Option<RunningTool> {
        self.entries()
            .get(&origin.task)
            .filter(|tool| tool.origin == *origin)
            .cloned()
    }

    fn track(
        self: &Arc<Self>,
        origin: &TaskOrigin,
        name: &str,
        cancel: &CancellationToken,
    ) -> RunningToolGuard {
        let task = RunningTool {
            origin: origin.clone(),
            // Only the process monitor knows when a command exits or yields its handle.
            quiet: matches!(
                name,
                "exec_command"
                    | agentelier_agent_context::SPEAK_TOOL
                    | agentelier_agent_session_store::QUESTION_TOOL
            ),
            cancel: cancel.clone(),
            done: CancellationToken::new(),
        };
        assert!(
            self.entries().insert(origin.task, task).is_none(),
            "Tool {} is already running",
            origin.task
        );
        RunningToolGuard {
            tools: Arc::clone(self),
            task: origin.task,
        }
    }
}

struct RunningToolGuard {
    tools: Arc<ActiveTools>,
    task: TaskId,
}

impl Drop for RunningToolGuard {
    fn drop(&mut self) {
        let entry = self
            .tools
            .entries()
            .remove(&self.task)
            .unwrap_or_else(|| panic!("Running tool {} lost its registration", self.task));
        entry.done.cancel();
    }
}

impl Admission {
    async fn acquire(self) -> Result<Permit, ToolResult> {
        Ok(match self {
            Self::Independent | Self::Control => Permit::Independent,
            Self::Shared(lock) => Permit::Shared {
                _guard: lock.read_owned().await,
            },
            Self::Exclusive(lock) => Permit::Exclusive {
                _guard: lock.write_owned().await,
            },
            Self::Desktop(desktop) => Permit::Desktop {
                _guard: desktop.try_acquire().ok_or_else(computer::busy)?,
            },
        })
    }
}

pub(crate) struct ToolRuntime {
    questions: Arc<questions::Inbox>,
    #[cfg(feature = "brp")]
    pub(crate) space: Arc<crate::space::Space>,
    definitions: Vec<ToolDefinition>,
    pub(crate) voice: Option<Arc<crate::voice::Voice>>,
    memory: Arc<Memory>,
    servers: Arc<McpServers>,
    processes: Arc<process::Processes>,
    background: BackgroundSink,
    computer: Arc<computer::SessionEnvironments>,
    desktop: Arc<computer::DesktopAccess>,
    jobs: Mutex<JoinSet<()>>,
    completed: Arc<Notify>,
    permits: Mutex<HashMap<SessionId, Weak<RwLock<()>>>>,
    active: Arc<ActiveTools>,
    stopping: Mutex<HashSet<SessionId>>,
    closing: CancellationToken,
    collaboration: collaboration::Collaborations,
    companion: tokio::sync::mpsc::UnboundedSender<CompanionCommand>,
}

impl ToolRuntime {
    pub(crate) fn new(
        skills: &Arc<SkillLibrary>,
        servers: &Arc<McpServers>,
        memory: &Arc<Memory>,
        lumi_space: &Path,
        client: &Arc<CodexClient>,
        edits: &Arc<crate::image_edits::ImageEdits>,
        voice: Option<crate::voice::Voice>,
        companion: tokio::sync::mpsc::UnboundedSender<CompanionCommand>,
        world_requests: world::Dispatch,
        background: BackgroundSink,
    ) -> Self {
        let completed = Arc::new(Notify::new());
        let processes = Arc::new(process::Processes::new(
            Arc::clone(&completed),
            Arc::clone(&background),
        ));
        let computer = Arc::new(computer::SessionEnvironments::default());
        let desktop = Arc::new(computer::DesktopAccess::new(voice.is_some()));
        let active = Arc::new(ActiveTools::default());
        let space = Arc::new(crate::space::Space::new(lumi_space));
        let questions = Arc::new(questions::Inbox::default());
        let mut definitions = vec![
            questions::definition(&questions),
            catalog::definition(),
            companion::definition(companion.clone()),
            process::exec_definition(&processes),
            process::stdin_definition(&processes),
            patch::definition(),
            view_image::definition(lumi_space),
            space::search(&space),
            space::change(&space),
            media::upload(client),
            artifacts::local_definition(lumi_space),
            artifacts::web_definition(),
            drawing::definition(lumi_space),
            artifacts::generation_definition(client),
            image_edit::definition(edits, client),
            computer::definition(&computer, &desktop),
            clock::current_definition(),
            clock::sleep_definition(),
            progress::definition(),
            control::list_definition(&processes),
            control::wait_definition(),
            control::cancel_definition(&active, &processes),
            skills::import_definition(skills),
            skills::delete_definition(skills),
            skills::create_definition(skills),
            memory::inspect(memory),
            memory::change(memory),
        ];
        definitions.push(sliders::definition());
        definitions.push(reply_artifacts::definition(skills));
        definitions.push(sliders::update_definition(Arc::clone(&world_requests)));
        definitions.push(world::definition(world_requests));
        definitions.extend(mcp::definitions(servers));
        let voice = voice.map(Arc::new);
        if let Some(voice) = &voice {
            definitions.push(speech::definition(
                Arc::clone(voice),
                Arc::clone(&desktop),
                Arc::clone(&computer),
            ));
        }
        Self {
            #[cfg(feature = "brp")]
            space,
            questions,
            definitions,
            voice,
            memory: Arc::clone(memory),
            servers: Arc::clone(servers),
            processes,
            background,
            computer,
            desktop,
            jobs: Mutex::default(),
            completed,
            permits: Mutex::default(),
            active,
            stopping: Mutex::default(),
            closing: CancellationToken::new(),
            collaboration: collaboration::Collaborations::default(),
            companion,
        }
    }

    pub(crate) fn session_tools(
        self: &Arc<Self>,
        session: SessionId,
        client: Arc<CodexClient>,
        shutdown: &CancellationToken,
    ) -> SessionTools {
        self.collaboration
            .for_session(self, session, client, shutdown)
    }

    pub(crate) fn doodles(&self) -> &agentelier_agent_desktop::doodle::Doodles {
        &self.desktop.doodles
    }

    #[cfg(feature = "brp")]
    pub(crate) fn show_doodle(
        &self,
        session: Option<SessionId>,
        preview: crate::DoodlePreview,
    ) -> Result<(), String> {
        use agentelier_agent_desktop::doodle::{Mark, Source};
        let _permit = Arc::clone(&self.desktop)
            .try_acquire()
            .ok_or("Desktop in use")?;
        self.doodles()
            .show(
                Source {
                    session: session.unwrap_or_default(),
                    turn: uuid::Uuid::new_v4(),
                },
                Mark {
                    shape: preview.shape,
                    color: preview.color,
                    ms: preview.ms,
                    window: None,
                    part: None,
                },
            )
            .map_err(|error| format!("{}: {}", error.code, error.message))
    }

    pub(crate) fn stop_all(&self) {
        self.closing.cancel();
        for tool in self.active.entries().values() {
            tool.cancel.cancel();
        }
        self.processes.stop_all();
        self.desktop.doodles.clear(None);
        self.servers.stop_all();
    }

    pub(crate) fn notify_companion(&self, command: CompanionCommand) {
        if self.companion.send(command).is_err() && !self.closing.is_cancelled() {
            panic!("Companion worker stopped before shutdown");
        }
    }

    pub(crate) fn forget_session(&self, id: SessionId) {
        self.notify_companion(CompanionCommand::Forget(id));
        self.stopping().remove(&id);
        self.processes.forget_session(id);
        self.computer.forget(id);
        self.desktop.doodles.clear(Some(id));
        self.collaboration.forget(id);
    }

    pub(crate) fn tool_activity(&self) -> ToolActivity {
        let mut activity = ToolActivity {
            questions: self.questions.pending(),
            ..Default::default()
        };
        for tool in self.active.entries().values() {
            if tool.quiet {
                activity.busy_sessions.insert(tool.origin.session);
            } else {
                activity.record(&tool.origin);
            }
        }
        self.processes.add_activity(&mut activity);
        self.collaboration
            .add_busy_sessions(&mut activity.busy_sessions);
        activity
    }

    fn stopping(&self) -> MutexGuard<'_, HashSet<SessionId>> {
        self.stopping
            .lock()
            .unwrap_or_else(|_| panic!("Session stopping lock was poisoned"))
    }

    pub(crate) fn has_work(&self, id: SessionId) -> bool {
        self.active
            .entries()
            .values()
            .any(|tool| tool.origin.session == id)
            || self.processes.has_work(id)
            || self.collaboration.has_work(id)
    }

    pub(crate) fn allow_new_turn(&self, id: SessionId, foreground_active: bool) -> bool {
        let mut stopping = self.stopping();
        if stopping.contains(&id) {
            if foreground_active || self.has_work(id) {
                return false;
            }
            stopping.remove(&id);
        }
        if !foreground_active {
            self.collaboration.reopen(id);
        }
        true
    }

    pub(crate) fn request_collaboration_stop(&self, id: SessionId) -> bool {
        self.collaboration.request_stop(id)
    }

    pub(crate) fn stop_session(&self, id: SessionId, stopped_turn: bool) -> bool {
        let mut stopping = self.stopping();
        let mut stopped_tool = false;
        for tool in self
            .active
            .entries()
            .values()
            .filter(|tool| tool.origin.session == id)
        {
            stopped_tool |= !tool.cancel.is_cancelled();
            tool.cancel.cancel();
        }
        let stopped_process = self.processes.stop_session(id);
        let stopped = stopped_turn || stopped_tool || stopped_process;
        if stopped {
            self.desktop.doodles.clear(Some(id));
            stopping.insert(id);
        }
        stopped
    }

    fn admission(&self, session: SessionId, name: &str) -> Admission {
        match name {
            computer::NAME => Admission::Desktop(Arc::clone(&self.desktop)),
            "exec_command"
            | agentelier_agent_context::SPEAK_TOOL
            | "write_stdin"
            | "clock.curr_time"
            | agentelier_agent_session_store::QUESTION_TOOL
            | "clock.sleep"
            | artifacts::LOCAL
            | artifacts::WEB
            | drawing::NAME
            | artifacts::GENERATE => Admission::Independent,
            catalog::NAME
            | companion::NAME
            | agentelier_agent_context::TaskProgress::NAME
            | "list_async_tasks"
            | "wait_for_tasks"
            | "cancel_async_tasks" => Admission::Control,
            name if collaboration::is_tool(name) => Admission::Control,
            _ => {
                let mut permits = self
                    .permits
                    .lock()
                    .unwrap_or_else(|_| panic!("Tool permit registry lock was poisoned"));
                permits.retain(|_, lock| lock.strong_count() != 0);
                let lock = match permits.get(&session).and_then(Weak::upgrade) {
                    Some(lock) => lock,
                    None => {
                        let lock = Arc::new(RwLock::new(()));
                        permits.insert(session, Arc::downgrade(&lock));
                        lock
                    }
                };
                if matches!(name, "view_image" | "open_video") {
                    Admission::Shared(lock)
                } else {
                    Admission::Exclusive(lock)
                }
            }
        }
    }

    fn jobs(&self) -> MutexGuard<'_, JoinSet<()>> {
        self.jobs
            .lock()
            .unwrap_or_else(|_| panic!("Tool runtime lock was poisoned"))
    }

    pub(crate) async fn reap_ready(&self) {
        self.completed.notified().await;
        self.processes.reap_ready();
        let mut jobs = self.jobs();
        while let Some(result) = jobs.try_join_next() {
            result.unwrap_or_else(|error| panic!("Tool execution failed: {error}"));
        }
    }

    pub(crate) async fn drain(&self) -> Result<(), String> {
        let mut jobs = std::mem::take(&mut *self.jobs());
        while let Some(result) = jobs.join_next().await {
            result.unwrap_or_else(|error| panic!("Tool execution failed during shutdown: {error}"));
        }
        self.servers.drain().await;
        let mut errors = self.collaboration.unsaved_errors();
        errors.extend(self.processes.drain().await.err());
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("；"))
        }
    }

    fn spawn_delegated(&self, run: impl Future<Output = ()> + 'static) {
        let completed = Arc::clone(&self.completed);
        self.jobs().spawn_local(async move {
            let _notify = JobCompleted(completed);
            run.await;
        });
    }

    async fn finish_session_tools(&self, id: SessionId) -> Result<(), String> {
        self.stop_session(id, false);
        let active: Vec<_> = self
            .active
            .entries()
            .values()
            .filter(|tool| tool.origin.session == id)
            .map(|tool| tool.done.clone())
            .collect();
        for done in active {
            done.cancelled().await;
        }
        self.processes.finish_session(id).await
    }

    async fn finish_delegated(&self, id: SessionId) -> Result<(), String> {
        self.finish_session_tools(id).await?;
        self.forget_session(id);
        Ok(())
    }
}

impl ToolRuntime {
    fn declarations(&self, model: &str, channel: ChatChannel) -> ToolDeclarations {
        let is_gpt_6 =
            model == "gpt-6" || model.starts_with("gpt-6.") || model.starts_with("gpt-6-");
        let mut clock_tools = Vec::new();
        let mut declarations: Vec<_> = self
            .definitions
            .iter()
            .filter_map(|definition| {
                if !is_gpt_6
                    && definition.declaration["name"]
                        == agentelier_agent_session_store::QUESTION_TOOL
                {
                    return None;
                }
                if definition.declaration["name"] == "open_video"
                    && (model != GPT_6_3_ASTRA || channel != ChatChannel::Api)
                {
                    return None;
                }
                let mut declaration = definition.declaration.clone();
                if let Some(name) = declaration["name"]
                    .as_str()
                    .and_then(|name| name.strip_prefix("clock."))
                {
                    declaration["name"] = json!(name);
                    clock_tools.push(declaration);
                    return None;
                }
                if declaration["async"] == true && (is_gpt_6 || declaration["name"] == "exec_command")
                    && declaration["name"] != agentelier_agent_session_store::QUESTION_TOOL
                    && declaration["name"] != agentelier_agent_context::SPEAK_TOOL {
                    declaration["parameters"]["properties"]["task_intent"] = json!({
                        "type":"string", "description":"Give the user one short, natural sentence in their language explaining what you are doing and why. No commands, paths, arguments, secrets or status labels."
                    });
                }
                if !is_gpt_6 && let Some(fields) = declaration.as_object_mut() {
                    fields.remove("async");
                }
                Some(declaration)
            })
            .collect();
        declarations.push(json!({
            "type": "namespace", "name": "clock", "description": "Read the clock or wait for a duration.",
            "tools": clock_tools,
        }));
        if is_gpt_6 {
            declarations.push(json!({"type": "web_search"}));
        }
        let mcp_targets = self.servers.append_tool_declarations(&mut declarations);
        ToolDeclarations {
            items: declarations,
            deferred: HashSet::new(),
            mcp_targets,
        }
    }

    fn dispatch(
        &self,
        invocation: ToolInvocation,
        destination: ToolDestination,
        cancel: CancellationToken,
        collaboration: Option<Arc<Handler>>,
    ) -> oneshot::Receiver<Result<(), String>> {
        let name = &invocation.task.name;
        let run: Arc<Handler> = if let Some(run) = collaboration {
            run
        } else if invocation.mcp_target.is_some() {
            let servers = Arc::clone(&self.servers);
            Arc::new(move |invocation, cancel, _| {
                mcp::call_tool(Arc::clone(&servers), invocation, cancel)
            })
        } else {
            let definition = self
                .definitions
                .iter()
                .find(|definition| definition.declaration["name"] == *name)
                .unwrap_or_else(|| panic!("Admitted tool {name} has no executor"));
            Arc::clone(&definition.run)
        };
        let origin = invocation.task.origin.clone();
        let background = (invocation.task.asynchronous
            && name != agentelier_agent_session_store::QUESTION_TOOL
            && name != agentelier_agent_context::SPEAK_TOOL)
            .then(|| {
                let command = (name == "exec_command")
                    .then(|| serde_json::from_str::<Value>(&invocation.arguments).ok())
                    .flatten()
                    .and_then(|args| args["cmd"].as_str().map(str::to_owned));
                (self.background)(BackgroundUpdate::Started {
                    origin: origin.clone(),
                    name: name.clone(),
                    command,
                    intent: invocation.task_intent.clone(),
                    at: Instant::now(),
                });
                Arc::clone(&self.background)
            });
        let admission = self.admission(origin.session, name);
        let computer = (name == computer::NAME).then(|| Arc::clone(&self.computer));
        let tracking = {
            let stopping = self.stopping();
            if self.closing.is_cancelled() || stopping.contains(&origin.session) {
                cancel.cancel();
            }
            self.active.track(&origin, name, &cancel)
        };
        let completed = Arc::clone(&self.completed);
        let (reply, receiver) = oneshot::channel();
        self.jobs().spawn_local(async move {
            let _notify = JobCompleted(completed);
            let _tracking = tracking;
            let mut outcome = Some(BackgroundOutcome::Unconfirmed);
            let result = async {
                let permit = {
                    // Poll once before recording the wait. Keep the same future in
                    // the fair lock queue while the journal write is in progress.
                    let mut acquire = std::pin::pin!(admission.acquire());
                    let mut queued = false;
                    loop {
                        tokio::select! {
                            biased;
                            () = cancel.cancelled(), if invocation.opening.is_none() => break Err(ToolResult {
                                execution: TaskExecution::Cancelled, resources: TaskResources::None,
                                text: "工具已在启动前取消。".to_owned(), attachments: Vec::new(),
                            }),
                            permit = &mut acquire => break permit,
                            () = std::future::ready(()), if !queued => {
                                destination.queue(&origin).await.map_err(|error| format!("无法保存工具排队记录：{error}"))?;
                                queued = true;
                            }
                        }
                    }
                };
                let (mut output, execution_us) = match permit {
                    Ok(_permit) => {
                        destination.start(&origin).await.map_err(|error| format!("无法保存工具启动记录：{error}"))?;
                        let started = std::time::Instant::now();
                        let output = run(invocation, cancel, destination.clone()).await;
                        (output, Some(started.elapsed().as_micros()))
                    }
                    Err(rejection) => (rejection, None),
                };
                tool_redaction::redact(&mut output.text);
                const SLOW_TOOL_US: u128 = 5_000_000;
                if !matches!(output.execution, TaskExecution::Succeeded)
                    || execution_us.is_some_and(|us| us >= SLOW_TOOL_US)
                {
                    tracing::debug!(session = %origin.session, task_id = %origin.task, ?output.execution, ?execution_us, "工具任务已结束");
                }
                let computer = computer.filter(|_| !output.attachments.is_empty());
                if background.is_some() {
                outcome = match output.resources {
                    // Once handed off, only the monitor can report a terminal outcome.
                    TaskResources::Held => None,
                    TaskResources::ReleaseUnconfirmed => Some(BackgroundOutcome::Unconfirmed),
                    _ => Some(match output.execution {
                        TaskExecution::Succeeded => BackgroundOutcome::Completed,
                        TaskExecution::Cancelled | TaskExecution::NotExecuted => BackgroundOutcome::Stopped,
                        TaskExecution::TimedOut => BackgroundOutcome::Failed("等待工具响应超时。".to_owned()),
                        _ => BackgroundOutcome::Failed(failure_summary(&output.text)),
                    }),
                };
                }
                let saved = destination.finish(ToolCompletion {
                    origin: origin.clone(), execution: output.execution, resources: output.resources,
                    text: output.text, attachments: output.attachments,
                }).await;
                if let Some(computer) = computer {
                    computer.finish_capture(&origin, saved.is_ok());
                }
                saved.map_err(|error| format!("工具结果交付失败：{error}"))
            }.await;
            if let (Some(send), Some(outcome)) = (background, outcome) {
                send(BackgroundUpdate::Finished {
                    task: origin.task,
                    outcome: if result.is_err() { BackgroundOutcome::Unconfirmed } else { outcome },
                    at: Instant::now(),
                });
            }
            if let Err(error) = &result {
                tracing::error!(session = %origin.session, task_id = %origin.task, %error, "会话工具任务提交失败");
            }
            drop(reply.send(result));
        });
        receiver
    }
}

struct JobCompleted(Arc<Notify>);

impl Drop for JobCompleted {
    fn drop(&mut self) {
        self.0.notify_one();
    }
}
