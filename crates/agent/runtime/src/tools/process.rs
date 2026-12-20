use super::{
    BackgroundOutcome, BackgroundSink, BackgroundUpdate, JobCompleted, ToolDefinition, ToolResult,
    working_directory,
};
use agentelier_agent_session_store::{
    ProcessExit, SessionId, TaskExecution, TaskId, TaskOrigin, TaskResources, tool_redaction,
};
use agentelier_agent_turns::{ToolDestination, ToolInvocation};
use process_wrap::tokio::{ChildWrapper, CommandWrap, CreationFlags, JobObject, KillOnDrop};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::ChildStdin,
    sync::{Mutex as AsyncMutex, Notify},
    task::JoinSet,
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

mod output;
use output::OutputBuffer;

const DEFAULT_YIELD_MS: u64 = 1000;
const MAX_YIELD_MS: u64 = 10_000;
const READ_CHUNK: usize = 8192;
const REAP_DEADLINE: Duration = Duration::from_secs(10);
const REGISTRATION_LIMIT: usize = 64;
const RECENT_REGISTRATIONS: usize = 8;

pub(super) fn exec_definition(processes: &Arc<Processes>) -> ToolDefinition {
    let processes = Arc::clone(processes);
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": "exec_command", "async": true,
            "description": "Run PowerShell 7 in the session directory. Wait for the command result before polling. Only a running process returns a session_id UUID for write_stdin.",
            "strict": false,
            "parameters": {
                "type": "object",
                "properties": {
                    "cmd": {"type": "string"},
                    "workdir": {"type": "string", "description": "Absolute or session-relative."},
                    "shell": {"type": "string"},
                    "open_stdin": {"type": "boolean", "description": "Default false. Set true only to send input later via write_stdin. Polling needs no input pipe."},
                    "yield_time_ms": {"type": "integer", "minimum": 0, "maximum": MAX_YIELD_MS}
                },
                "required": ["cmd"], "additionalProperties": false
            }
        }),
        run: Arc::new(move |invocation, cancel, destination| {
            let processes = Arc::clone(&processes);
            Box::pin(async move { processes.exec(invocation, cancel, destination).await })
        }),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExecArguments {
    cmd: String,
    workdir: Option<PathBuf>,
    shell: Option<PathBuf>,
    #[serde(default)]
    open_stdin: bool,
    yield_time_ms: Option<u64>,
}

pub(super) fn stdin_definition(processes: &Arc<Processes>) -> ToolDefinition {
    let processes = Arc::clone(processes);
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": "write_stdin", "strict": false,
            "description": "Poll any exec_command session. Sending chars requires open_stdin=true at launch. Close stdin when done sending input.",
            "parameters": {
                "type": "object", "required": ["session_id"], "additionalProperties": false,
                "properties": {
                    "session_id": {"type": "string", "description": "Exact session_id UUID from exec_command, not a task ID or sequence number."},
                    "chars": {"type": "string"},
                    "close_stdin": {"type": "boolean"},
                    "yield_time_ms": {"type": "integer", "minimum": 0, "maximum": MAX_YIELD_MS}
                }
            }
        }),
        run: Arc::new(move |invocation, cancel, _| {
            let processes = Arc::clone(&processes);
            Box::pin(async move { processes.write_stdin(invocation, cancel).await })
        }),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StdinArguments {
    session_id: Uuid,
    chars: Option<String>,
    #[serde(default)]
    close_stdin: bool,
    yield_time_ms: Option<u64>,
}

pub(super) struct Processes {
    background: BackgroundSink,
    entries: Mutex<Registry>,
    monitors: Mutex<JoinSet<()>>,
    completed: Arc<Notify>,
}

#[derive(Default)]
struct Registry {
    entries: HashMap<Uuid, Registration>,
    uses: u64,
}

struct Registration {
    process: Arc<Process>,
    last_used: u64,
    evicting: bool,
}

struct ProcessUse(Arc<Process>);

impl ProcessUse {
    fn new(process: Arc<Process>) -> Self {
        process.users.fetch_add(1, Ordering::Relaxed);
        Self(process)
    }
}

impl Drop for ProcessUse {
    fn drop(&mut self) {
        self.0.users.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Processes {
    pub(super) fn stop_all(&self) {
        for entry in self.registry().entries.values() {
            entry.process.terminate.cancel();
        }
    }

    pub(super) fn forget_session(&self, session: SessionId) {
        self.registry()
            .entries
            .retain(|_, entry| entry.process.origin.session != session);
    }

    pub(super) fn add_activity(&self, activity: &mut super::ToolActivity) {
        for entry in self.registry().entries.values() {
            let state = entry.process.state();
            if state.exit.is_some() && state.release_error.is_none() {
                continue;
            }
            if state.handed_off || state.publishing_exit || state.release_error.is_some() {
                activity.busy_sessions.insert(entry.process.origin.session);
                if state.handed_off && state.exit.is_none() {
                    activity.detached.insert(entry.process.origin.task);
                }
            } else {
                activity.record(&entry.process.origin);
            }
        }
    }

    pub(super) fn has_work(&self, session: SessionId) -> bool {
        self.registry().entries.values().any(|entry| {
            let process = &entry.process;
            if process.origin.session != session {
                return false;
            }
            let state = process.state();
            state.exit.is_none() || state.release_error.is_some()
        })
    }

    pub(super) fn stop_session(&self, session: SessionId) -> bool {
        let registry = self.registry();
        let mut stopped = false;
        for entry in registry.entries.values() {
            let process = &entry.process;
            if process.origin.session == session && process.state().exit.is_none() {
                stopped |= !process.terminate.is_cancelled();
                process.terminate.cancel();
            }
        }
        stopped
    }

    pub(super) async fn finish_session(&self, session: SessionId) -> Result<(), String> {
        let processes: Vec<_> = self
            .registry()
            .entries
            .values()
            .filter(|entry| entry.process.origin.session == session)
            .map(|entry| Arc::clone(&entry.process))
            .collect();
        let mut errors = Vec::new();
        for process in processes {
            process.terminate.cancel();
            process.wait_for_exit().await;
            if let Some(reason) = process.state().release_error.clone() {
                errors.push(format!("进程任务 {}：{reason}", process.origin.task));
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("；"))
        }
    }

    pub(super) fn stop_task(&self, origin: &TaskOrigin) -> Option<(Arc<Process>, bool)> {
        let process = self
            .registry()
            .entries
            .values()
            .find(|entry| entry.process.origin == *origin)
            .map(|entry| Arc::clone(&entry.process))?;
        let signalled = {
            let state = process.state();
            if state.exit.is_some() && state.release_error.is_none() {
                return None;
            }
            if state.exit.is_none() {
                process.terminate.cancel();
                true
            } else {
                false
            }
        };
        Some((process, signalled))
    }

    pub(super) fn task_processes(
        &self,
        session: SessionId,
    ) -> HashMap<TaskId, (Uuid, TaskResources)> {
        self.registry()
            .entries
            .iter()
            .filter_map(|(&id, entry)| {
                let process = &entry.process;
                if process.origin.session != session {
                    return None;
                }
                let state = process.state();
                let resources = if state.release_error.is_some() {
                    TaskResources::ReleaseUnconfirmed
                } else if state.exit.is_some() {
                    TaskResources::None
                } else if process.terminate.is_cancelled() || state.publishing_exit {
                    TaskResources::Releasing
                } else {
                    TaskResources::Held
                };
                Some((process.origin.task, (id, resources)))
            })
            .collect()
    }

    pub(super) fn new(completed: Arc<Notify>, background: BackgroundSink) -> Self {
        Self {
            background,
            entries: Mutex::default(),
            monitors: Mutex::default(),
            completed,
        }
    }

    fn monitors(&self) -> MutexGuard<'_, JoinSet<()>> {
        self.monitors
            .lock()
            .unwrap_or_else(|_| panic!("Process monitor lock was poisoned"))
    }

    pub(super) fn reap_ready(&self) {
        let mut monitors = self.monitors();
        while let Some(result) = monitors.try_join_next() {
            result.unwrap_or_else(|error| panic!("Process monitor failed: {error}"));
        }
        drop(monitors);
        self.prune();
    }

    fn registry(&self) -> MutexGuard<'_, Registry> {
        self.entries
            .lock()
            .unwrap_or_else(|_| panic!("Process registry lock was poisoned"))
    }

    fn prune(&self) {
        let mut registry = self.registry();
        registry.entries.retain(|_, entry| {
            let state = entry.process.state();
            !entry.evicting || state.exit.is_none() || state.release_error.is_some()
        });
        let remaining = registry
            .entries
            .values()
            .filter(|entry| !entry.evicting)
            .count();
        if remaining <= REGISTRATION_LIMIT {
            return;
        }
        let mut ordered: Vec<_> = registry.entries.iter().collect();
        ordered.sort_unstable_by_key(|(_, entry)| std::cmp::Reverse(entry.last_used));
        let mut candidates: Vec<_> = ordered
            .into_iter()
            .skip(RECENT_REGISTRATIONS)
            .filter_map(|(&id, entry)| {
                if entry.evicting || entry.process.users.load(Ordering::Relaxed) != 0 {
                    return None;
                }
                let state = entry.process.state();
                if state.publishing_exit || state.release_error.is_some() {
                    return None;
                }
                Some((state.exit.is_none(), entry.last_used, id))
            })
            .collect();
        candidates.sort_unstable();
        for (active, _, id) in candidates.into_iter().take(remaining - REGISTRATION_LIMIT) {
            if active {
                let entry = registry
                    .entries
                    .get_mut(&id)
                    .unwrap_or_else(|| panic!("Eviction candidate {id} disappeared"));
                entry.evicting = true;
                entry.process.terminate.cancel();
            } else {
                registry.entries.remove(&id);
            }
            tracing::debug!(process_id = %id, active, "已选定需要回收的进程登记");
        }
    }

    async fn exec(
        &self,
        invocation: ToolInvocation,
        cancel: CancellationToken,
        destination: ToolDestination,
    ) -> ToolResult {
        let arguments: ExecArguments = match serde_json::from_str(&invocation.arguments) {
            Ok(arguments) => arguments,
            Err(error) => return failure(format!("命令参数无效：{error}")),
        };
        let base = invocation.task.directory.as_deref();
        let wait = Duration::from_millis(
            arguments
                .yield_time_ms
                .unwrap_or(DEFAULT_YIELD_MS)
                .min(MAX_YIELD_MS),
        );
        let started = Instant::now();
        let command = (!invocation.task.asynchronous).then(|| arguments.cmd.clone());
        let mut child = match start_command(base, arguments) {
            Ok(process) => process,
            Err(error) => return failure(format!("无法启动命令：{error}")),
        };
        let id = Uuid::new_v4();
        let process = Arc::new(Process {
            origin: invocation.task.origin,
            state: Mutex::default(),
            stdin: AsyncMutex::new(child.stdin().take()),
            interaction: AsyncMutex::new(()),
            users: AtomicUsize::new(0),
            changed: Notify::new(),
            terminate: CancellationToken::new(),
        });
        let _reservation = ProcessUse::new(Arc::clone(&process));
        {
            let mut registry = self.registry();
            registry.uses += 1;
            let last_used = registry.uses;
            registry.entries.insert(
                id,
                Registration {
                    process: Arc::clone(&process),
                    last_used,
                    evicting: false,
                },
            );
        }
        tracing::debug!(session = %process.origin.session, turn = %process.origin.turn,
            task_id = %process.origin.task, process_id = %id, pid = ?child.id(), "已启动本地命令");
        let owner = Arc::clone(&process);
        let completed = Arc::clone(&self.completed);
        let background = Arc::clone(&self.background);
        self.monitors().spawn(async move {
            let _notify = JobCompleted(completed);
            owner.monitor(id, child, destination, background).await;
        });
        self.prune();
        let cancelled = tokio::select! {
            biased;
            () = process.wait_for_exit() => false,
            () = cancel.cancelled() => true,
            () = tokio::time::sleep(wait) => false,
        };
        if cancelled {
            process.terminate.cancel();
            process.wait_for_exit().await;
        }
        let result = {
            let mut state = process.state();
            let stopped = state.stopped;
            let result = state.consume(id, cancelled || stopped);
            // Publish the handoff under the exit lock so even a very short job starts before it finishes.
            if result.resources == TaskResources::Held {
                state.handed_off = true;
                if let Some(command) = command {
                    (self.background)(BackgroundUpdate::Started {
                        origin: process.origin.clone(),
                        name: invocation.task.name,
                        command: Some(command),
                        intent: invocation.task_intent,
                        at: started,
                    });
                }
            }
            result
        };
        if result.resources == TaskResources::None {
            self.registry().entries.remove(&id);
        }
        result
    }

    async fn write_stdin(
        &self,
        invocation: ToolInvocation,
        cancel: CancellationToken,
    ) -> ToolResult {
        let arguments: StdinArguments = match serde_json::from_str(&invocation.arguments) {
            Ok(arguments) => arguments,
            Err(error) => return failure(format!("交互参数无效：{error}")),
        };
        let reservation = {
            let mut registry = self.registry();
            registry.uses += 1;
            let last_used = registry.uses;
            match registry.entries.get_mut(&arguments.session_id) {
                Some(entry) if entry.process.origin.session == invocation.task.origin.session => {
                    if entry.evicting {
                        return failure("此进程正在回收。".to_owned());
                    }
                    entry.last_used = last_used;
                    ProcessUse::new(Arc::clone(&entry.process))
                }
                _ => return failure("进程标识在当前会话中已失效。".to_owned()),
            }
        };
        let process = &reservation.0;
        let id = arguments.session_id;
        let wait = Duration::from_millis(
            arguments
                .yield_time_ms
                .unwrap_or(DEFAULT_YIELD_MS)
                .min(MAX_YIELD_MS),
        );
        let _interaction = tokio::select! {
            biased;
            () = cancel.cancelled() => return interaction_cancelled(),
            guard = process.interaction.lock() => guard,
        };
        let deadline = tokio::time::Instant::now() + wait;
        if arguments.close_stdin
            || arguments
                .chars
                .as_ref()
                .is_some_and(|chars| !chars.is_empty())
        {
            let input = process.write(arguments.chars, arguments.close_stdin);
            tokio::select! {
                biased;
                () = cancel.cancelled() => return interaction_cancelled(),
                result = input => {
                    if let Err(error) = result {
                        return failure(format!("无法写入进程输入：{error}"));
                    }
                }
                () = tokio::time::sleep_until(deadline) => {
                    return failure("等待进程读取输入超时，部分输入可能已经送达。".to_owned());
                }
            }
        }
        tokio::select! {
            biased;
            () = cancel.cancelled() => interaction_cancelled(),
            () = process.wait_for_output() => process.state().consume(id, false),
            () = tokio::time::sleep_until(deadline) => process.state().consume(id, false),
        }
    }

    pub(super) async fn drain(&self) -> Result<(), String> {
        self.stop_all();
        let mut monitors = std::mem::take(&mut *self.monitors());
        while let Some(result) = monitors.join_next().await {
            result
                .unwrap_or_else(|error| panic!("Process monitor failed during shutdown: {error}"));
        }
        let mut registry = self.registry();
        let failure = registry.entries.iter().find_map(|(id, entry)| {
            entry
                .process
                .state()
                .release_error
                .as_ref()
                .map(|error| format!("进程 {id} 回收未确认：{error}"))
        });
        registry.entries.clear();
        failure.map_or(Ok(()), Err)
    }
}

#[derive(Default)]
struct ProcessState {
    handed_off: bool,
    stopped: bool,
    stdout: OutputBuffer,
    stderr: OutputBuffer,
    exit: Option<Result<ExitStatus, String>>,
    capture_error: Option<String>,
    release_error: Option<String>,
    publishing_exit: bool,
    final_output_consumed: bool,
}

pub(super) struct Process {
    origin: TaskOrigin,
    state: Mutex<ProcessState>,
    stdin: AsyncMutex<Option<ChildStdin>>,
    interaction: AsyncMutex<()>,
    users: AtomicUsize,
    changed: Notify,
    terminate: CancellationToken,
}

impl Process {
    pub(super) async fn wait_for_cleanup(&self) -> Result<(), String> {
        self.wait_for_exit().await;
        self.state().release_error.clone().map_or(Ok(()), Err)
    }

    fn state(&self) -> MutexGuard<'_, ProcessState> {
        self.state
            .lock()
            .unwrap_or_else(|_| panic!("Process output lock was poisoned"))
    }

    async fn wait_for_exit(&self) {
        self.wait_until(|state| state.exit.is_some()).await;
    }

    async fn wait_for_output(&self) {
        self.wait_until(|state| {
            state.exit.is_some() || !state.stdout.is_empty() || !state.stderr.is_empty()
        })
        .await;
    }

    async fn wait_until(&self, ready: impl Fn(&ProcessState) -> bool) {
        loop {
            let changed = self.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            if ready(&self.state()) {
                return;
            }
            changed.await;
        }
    }

    async fn write(&self, chars: Option<String>, close: bool) -> io::Result<()> {
        let mut stream = self.stdin.lock().await;
        if let Some(chars) = chars.filter(|chars| !chars.is_empty()) {
            let writer = stream
                .as_mut()
                .ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "标准输入已关闭"))?;
            writer.write_all(chars.as_bytes()).await?;
        }
        if close {
            stream.take();
        }
        Ok(())
    }

    async fn monitor(
        self: Arc<Self>,
        id: Uuid,
        mut child: Box<dyn ChildWrapper>,
        destination: ToolDestination,
        background: BackgroundSink,
    ) {
        let stdout = child
            .stdout()
            .take()
            .unwrap_or_else(|| panic!("Process has no stdout pipe"));
        let stderr = child
            .stderr()
            .take()
            .unwrap_or_else(|| panic!("Process has no stderr pipe"));
        let mut captures = JoinSet::new();
        let owner = Arc::clone(&self);
        captures.spawn(async move { owner.capture(stdout, |state| &mut state.stdout).await });
        let owner = Arc::clone(&self);
        captures.spawn(async move { owner.capture(stderr, |state| &mut state.stderr).await });
        // JobObjectChild waits for both the shell and its descendants.
        let (exit, stopped) = tokio::select! {
            biased;
            result = child.wait() => (result, false),
            () = self.terminate.cancelled() => (terminate_job(child.as_mut()).await, true),
        };
        let exit = exit.map_err(|error| {
            let mut text = error.to_string();
            tool_redaction::redact(&mut text);
            text
        });
        self.state().publishing_exit = true;
        tracing::debug!(session = %self.origin.session, task_id = %self.origin.task,
            process_id = %id, ?exit, "本地命令进程树等待结束，开始收尾");
        drop(child);
        self.stdin.lock().await.take();
        let capture = tokio::time::timeout(REAP_DEADLINE, async {
            let mut failure = None;
            while let Some(result) = captures.join_next().await {
                if let Err(error) =
                    result.unwrap_or_else(|error| panic!("Process output capture failed: {error}"))
                {
                    failure = Some(error.to_string());
                }
            }
            failure
        })
        .await;
        let (capture_error, mut release_error) = match capture {
            Ok(error) => (error, exit.as_ref().err().cloned()),
            Err(_) => {
                captures.shutdown().await;
                (None, Some("进程输出采集未在期限内收束。".to_owned()))
            }
        };
        let fact = ProcessExit {
            process: id,
            stopped,
            exit_code: exit.as_ref().ok().and_then(ExitStatus::code),
            release_error: release_error.clone(),
        };
        if let Err(error) = destination.process_exit(&self.origin, fact).await {
            tracing::error!(session = %self.origin.session, process_id = %id, %error, "无法保存进程退出记录");
            release_error = Some(format!("无法保存进程退出记录：{error}"));
        }
        {
            let mut state = self.state();
            if state.handed_off {
                let outcome = if release_error.is_some() {
                    BackgroundOutcome::Unconfirmed
                } else if stopped {
                    BackgroundOutcome::Stopped
                } else if exit.as_ref().is_ok_and(ExitStatus::success) {
                    BackgroundOutcome::Completed
                } else {
                    BackgroundOutcome::Failed(super::exit_failure(
                        exit.as_ref().ok().and_then(ExitStatus::code),
                    ))
                };
                background(BackgroundUpdate::Finished {
                    task: self.origin.task,
                    outcome,
                    at: Instant::now(),
                });
            }
            state.exit = Some(exit);
            state.stopped = stopped;
            state.capture_error = capture_error;
            state.release_error = release_error;
            state.publishing_exit = false;
        }
        self.changed.notify_waiters();
        tracing::debug!(session = %self.origin.session, task_id = %self.origin.task,
            process_id = %id, "本地命令收尾结束");
    }

    async fn capture(
        &self,
        mut pipe: impl AsyncRead + Unpin,
        stream: fn(&mut ProcessState) -> &mut OutputBuffer,
    ) -> io::Result<()> {
        let mut bytes = [0; READ_CHUNK];
        // Keep undecided bytes outside ProcessState so polling cannot split a credential.
        let mut filter = tool_redaction::Stream::default();
        loop {
            match pipe.read(&mut bytes).await {
                Ok(read) if read != 0 => filter.push(&bytes[..read], |clean| {
                    stream(&mut self.state()).push(clean);
                    self.changed.notify_waiters();
                }),
                end => {
                    stream(&mut self.state()).push(&filter.finish());
                    self.changed.notify_waiters();
                    return end.map(|_| ());
                }
            }
        }
    }
}

impl ProcessState {
    fn consume(&mut self, id: Uuid, cancelled: bool) -> ToolResult {
        let stdout = std::mem::take(&mut self.stdout);
        let stderr = std::mem::take(&mut self.stderr);
        let mut output = json!({});
        if let Some(error) = &self.capture_error {
            output["capture_error"] = json!(error);
        }
        if self.exit.is_some() {
            output["output_consumed"] = json!(self.final_output_consumed);
            self.final_output_consumed = true;
        }
        let resources = if let Some(error) = &self.release_error {
            output["cleanup_error"] = json!(error);
            TaskResources::ReleaseUnconfirmed
        } else if self.exit.is_some() {
            TaskResources::None
        } else {
            TaskResources::Held
        };
        let succeeded = match &self.exit {
            Some(Ok(exit)) => {
                output["exit_code"] = json!(exit.code());
                exit.success()
            }
            Some(Err(error)) => {
                output["error"] = json!(error);
                false
            }
            None => {
                output["session_id"] = json!(id);
                true
            }
        };
        let execution = if cancelled {
            TaskExecution::Cancelled
        } else if succeeded {
            TaskExecution::Succeeded
        } else {
            TaskExecution::Failed
        };
        ToolResult {
            execution,
            resources,
            text: output::encode(output, stdout, stderr),
            attachments: Vec::new(),
        }
    }
}

async fn terminate_job(child: &mut dyn ChildWrapper) -> io::Result<ExitStatus> {
    child.start_kill()?;
    tokio::time::timeout(REAP_DEADLINE, child.wait())
        .await
        .map_err(|_| io::Error::other("无法在期限内确认进程树已退出"))?
}

fn start_command(
    base: Option<&Path>,
    arguments: ExecArguments,
) -> io::Result<Box<dyn ChildWrapper>> {
    let shell = arguments.shell.unwrap_or_else(|| PathBuf::from("pwsh.exe"));
    let shell_name = shell
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let directory = working_directory(base, arguments.workdir.as_deref())
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    let mut command = CommandWrap::with_new(&shell, |command| {
        if shell_name.eq_ignore_ascii_case("pwsh") {
            // A windowless PowerShell can encode redirected output using the system code page.
            // Parse the original command separately so leading using and param remain legal.
            // A dot-sourced block would otherwise mask failure of its last pipeline.
            command.args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-CommandWithArgs",
                concat!(
                    "[Console]::OutputEncoding = [Text.UTF8Encoding]::new(); ",
                    r#". ([scriptblock]::Create($args[0] + "`nif (-not `$?) { exit 1 }"))"#,
                ),
            ]);
        } else if shell_name.eq_ignore_ascii_case("cmd") {
            command.args(["/D", "/C"]);
        } else {
            command.arg("-c");
        }
        if let Some(directory) = directory {
            command.current_dir(directory);
        }
        // An idle pipe makes tools like rg read stdin instead of searching the working directory.
        let stdin = if arguments.open_stdin {
            Stdio::piped()
        } else {
            Stdio::null()
        };
        command
            .arg(arguments.cmd)
            .stdin(stdin)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
    });
    command
        .wrap(KillOnDrop)
        .wrap(CreationFlags(CREATE_NO_WINDOW.0))
        .wrap(JobObject);
    command.spawn()
}

fn failure(reason: String) -> ToolResult {
    ToolResult {
        execution: TaskExecution::Failed,
        resources: TaskResources::None,
        text: json!({"error": reason}).to_string(),
        attachments: Vec::new(),
    }
}

fn interaction_cancelled() -> ToolResult {
    ToolResult {
        execution: TaskExecution::Cancelled,
        resources: TaskResources::None,
        text: "已取消本次进程交互。".to_owned(),
        attachments: Vec::new(),
    }
}
