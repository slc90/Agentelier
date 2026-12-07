use super::{ToolDefinition, ToolResult};
use agentelier_agent_session_store::{TaskExecution, TaskOrigin, TaskResources};
use agentelier_agent_turns::ToolInvocation;
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::{Child, ChildStdin, Command},
    sync::{Mutex as AsyncMutex, Notify},
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const DEFAULT_YIELD_MS: u64 = 1000;
const MAX_YIELD_MS: u64 = 10_000;
const READ_CHUNK: usize = 8192;

pub(super) fn exec_definition(processes: &Arc<Processes>) -> ToolDefinition {
    let processes = Arc::clone(processes);
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": "exec_command", "async": true,
            "description": "Run a local shell command. Returns output and an exit code, or a session_id while the command keeps running.",
            "strict": false,
            "parameters": {
                "type": "object",
                "properties": {
                    "cmd": {"type": "string", "description": "Command to execute"},
                    "workdir": {"type": "string", "description": "Working directory for this command"},
                    "shell": {"type": "string", "description": "Shell executable. Defaults to PowerShell 7 (pwsh.exe)"},
                    "yield_time_ms": {"type": "integer", "minimum": 0, "maximum": MAX_YIELD_MS}
                },
                "required": ["cmd"], "additionalProperties": false
            }
        }),
        run: Arc::new(move |invocation, cancel| {
            let processes = Arc::clone(&processes);
            Box::pin(async move { processes.exec(invocation, cancel).await })
        }),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExecArguments {
    cmd: String,
    workdir: Option<PathBuf>,
    shell: Option<PathBuf>,
    yield_time_ms: Option<u64>,
}

pub(super) fn stdin_definition(processes: &Arc<Processes>) -> ToolDefinition {
    let processes = Arc::clone(processes);
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": "write_stdin", "strict": false,
            "description": "Interact with an exec_command session. Supply chars to write, close_stdin to signal EOF, or omit both to read available output.",
            "parameters": {
                "type": "object", "required": ["session_id"], "additionalProperties": false,
                "properties": {
                    "session_id": {"type": "string"},
                    "chars": {"type": "string"},
                    "close_stdin": {"type": "boolean"},
                    "yield_time_ms": {"type": "integer", "minimum": 0, "maximum": MAX_YIELD_MS}
                }
            }
        }),
        run: Arc::new(move |invocation, cancel| {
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

#[derive(Default)]
pub(super) struct Processes(Mutex<HashMap<Uuid, Arc<Process>>>);

impl Processes {
    fn entries(&self) -> MutexGuard<'_, HashMap<Uuid, Arc<Process>>> {
        self.0
            .lock()
            .unwrap_or_else(|_| panic!("Process registry lock was poisoned"))
    }

    async fn exec(&self, invocation: ToolInvocation, cancel: CancellationToken) -> ToolResult {
        let arguments: ExecArguments = match serde_json::from_str(&invocation.arguments) {
            Ok(arguments) => arguments,
            Err(error) => return failure(format!("命令参数无效：{error}")),
        };
        let base = invocation
            .task
            .directory
            .as_deref()
            .unwrap_or_else(|| panic!("Admitted command has no working directory"));
        let wait = Duration::from_millis(
            arguments
                .yield_time_ms
                .unwrap_or(DEFAULT_YIELD_MS)
                .min(MAX_YIELD_MS),
        );
        let mut child = match command(base, arguments).spawn() {
            Ok(child) => child,
            Err(error) => return failure(format!("无法启动命令：{error}")),
        };
        let id = Uuid::new_v4();
        let process = Arc::new(Process {
            origin: invocation.task.origin,
            state: Mutex::default(),
            stdin: AsyncMutex::new(child.stdin.take()),
            interaction: AsyncMutex::new(()),
            changed: Notify::new(),
            terminate: CancellationToken::new(),
        });
        self.entries().insert(id, Arc::clone(&process));
        tracing::debug!(session = %process.origin.session, turn = %process.origin.turn,
            task_id = %process.origin.task, process_id = %id, pid = ?child.id(), "已启动本地命令");
        tokio::spawn(Arc::clone(&process).monitor(child));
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
        let result = process.consume(id, cancelled);
        if result.resources == TaskResources::None {
            self.entries().remove(&id);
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
        let process = self
            .entries()
            .get(&arguments.session_id)
            .filter(|process| process.origin.session == invocation.task.origin.session)
            .cloned();
        let Some(process) = process else {
            return failure("进程标识在当前会话中已失效。".to_owned());
        };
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
            () = process.wait_for_output() => process.consume(id, false),
            () = tokio::time::sleep_until(deadline) => process.consume(id, false),
        }
    }

    pub(super) async fn drain(&self) {
        let processes: Vec<_> = self.entries().drain().map(|(_, process)| process).collect();
        for process in &processes {
            process.terminate.cancel();
        }
        for process in processes {
            process.wait_for_exit().await;
        }
    }
}

#[derive(Default)]
struct ProcessState {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    exit: Option<Result<ExitStatus, String>>,
    capture_error: Option<String>,
    final_output_consumed: bool,
}

struct Process {
    origin: TaskOrigin,
    state: Mutex<ProcessState>,
    stdin: AsyncMutex<Option<ChildStdin>>,
    interaction: AsyncMutex<()>,
    changed: Notify,
    terminate: CancellationToken,
}

impl Process {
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

    async fn monitor(self: Arc<Self>, mut child: Child) {
        let stdout = child
            .stdout
            .take()
            .unwrap_or_else(|| panic!("Process has no stdout pipe"));
        let stderr = child
            .stderr
            .take()
            .unwrap_or_else(|| panic!("Process has no stderr pipe"));
        let wait = async {
            tokio::select! {
                biased;
                result = child.wait() => result,
                () = self.terminate.cancelled() => {
                    child.kill().await?;
                    child.wait().await
                }
            }
        };
        let (exit, stdout, stderr) = tokio::join!(
            wait,
            self.capture(stdout, |state| &mut state.stdout),
            self.capture(stderr, |state| &mut state.stderr)
        );
        self.stdin.lock().await.take();
        {
            let mut state = self.state();
            state.exit = Some(exit.map_err(|error| error.to_string()));
            state.capture_error = stdout.and(stderr).err().map(|error| error.to_string());
        }
        self.changed.notify_waiters();
    }

    async fn capture(
        &self,
        mut pipe: impl AsyncRead + Unpin,
        stream: fn(&mut ProcessState) -> &mut Vec<u8>,
    ) -> io::Result<()> {
        let mut bytes = [0; READ_CHUNK];
        loop {
            let read = pipe.read(&mut bytes).await?;
            if read == 0 {
                return Ok(());
            }
            stream(&mut self.state()).extend_from_slice(&bytes[..read]);
            self.changed.notify_waiters();
        }
    }

    fn consume(&self, id: Uuid, cancelled: bool) -> ToolResult {
        let mut state = self.state();
        let stdout = std::mem::take(&mut state.stdout);
        let stderr = std::mem::take(&mut state.stderr);
        let mut output = json!({
            "stdout": String::from_utf8_lossy(&stdout),
            "stderr": String::from_utf8_lossy(&stderr),
        });
        if let Some(error) = &state.capture_error {
            output["capture_error"] = json!(error);
        }
        if state.exit.is_some() {
            output["output_consumed"] = json!(state.final_output_consumed);
            state.final_output_consumed = true;
        }
        let resources = if state.exit.is_some() {
            TaskResources::None
        } else {
            TaskResources::Held
        };
        let succeeded = match &state.exit {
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
            text: output.to_string(),
            attachments: Vec::new(),
        }
    }
}

fn command(base: &Path, arguments: ExecArguments) -> Command {
    let shell = arguments.shell.unwrap_or_else(|| PathBuf::from("pwsh.exe"));
    let shell_name = shell
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let directory = arguments
        .workdir
        .map_or_else(|| base.to_path_buf(), |path| base.join(path));
    let mut command = Command::new(&shell);
    if shell_name.eq_ignore_ascii_case("pwsh") {
        command.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command"]);
    } else if shell_name.eq_ignore_ascii_case("cmd") {
        command.args(["/D", "/C"]);
    } else {
        command.arg("-c");
    }
    command
        .arg(arguments.cmd)
        .current_dir(directory)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    command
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
