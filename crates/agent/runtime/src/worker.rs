use crate::account::{AccessCredential, AccessError, AccountState, Agent, LoginError};
use crate::sessions::{ResponseResult, Session, SessionId};
use std::{
    collections::{HashMap, hash_map::Entry},
    fmt, io,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
    thread::{self, JoinHandle},
};
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinSet,
};
use tokio_util::sync::CancellationToken;
use tracing::debug;

pub enum WorkerCommand {
    Reply {
        operation_id: u64,
        session: Arc<Session>,
    },
    NameSession {
        session_id: SessionId,
        operation_id: u64,
        model: String,
        first_message: String,
    },
    LoadModels,
    Restore(Option<PathBuf>),
    Login {
        operation_id: u64,
        directory: PathBuf,
    },
    AccessCredential(oneshot::Sender<Result<AccessCredential, WorkerAccessError>>),
}

pub enum WorkerEvent {
    ChatProgress {
        session_id: SessionId,
        operation_id: u64,
        assistant: String,
    },
    ChatFinished {
        session_id: SessionId,
        operation_id: u64,
        assistant: String,
        result: ResponseResult,
    },
    SessionNamed {
        session_id: SessionId,
        operation_id: u64,
        result: Result<String, String>,
    },
    ModelsLoaded(Result<Vec<crate::models::Model>, String>),
    Restored(AccountState),
    AuthorizationLink {
        operation_id: u64,
        url: String,
    },
    LoginFinished {
        operation_id: u64,
        result: Result<(), LoginError>,
    },
    AccountChanged(AccountState),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerAccessError {
    Closed,
    Access(AccessError),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubmitError {
    Closed,
    DuplicateOperation,
}

impl fmt::Display for SubmitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Closed => "Agent 后台已开始关闭",
            Self::DuplicateOperation => "Agent 已接收相同编号的操作",
        })
    }
}

impl std::error::Error for SubmitError {}

struct LoginSignal {
    cancellation: CancellationToken,
    running: bool,
}

#[derive(Default)]
struct Shared {
    agent: Agent,
    logins: Mutex<HashMap<u64, LoginSignal>>,
    replies: Mutex<HashMap<u64, CancellationToken>>,
    shutdown: CancellationToken,
}

impl Shared {
    fn replies(&self) -> MutexGuard<'_, HashMap<u64, CancellationToken>> {
        self.replies
            .lock()
            .unwrap_or_else(|_| panic!("Reply cancellation lock was poisoned"))
    }

    fn logins(&self) -> MutexGuard<'_, HashMap<u64, LoginSignal>> {
        self.logins
            .lock()
            .unwrap_or_else(|_| panic!("Agent command lock was poisoned"))
    }
}

pub struct Worker {
    shared: Arc<Shared>,
    sender: mpsc::UnboundedSender<WorkerCommand>,
    thread: Option<JoinHandle<()>>,
}

type Deliver = Arc<dyn Fn(WorkerEvent) + Send + Sync>;

impl Worker {
    pub fn spawn(deliver: impl Fn(WorkerEvent) + Send + Sync + 'static) -> io::Result<Self> {
        let shared = Arc::new(Shared::default());
        let (sender, receiver) = mpsc::unbounded_channel();
        let thread_shared = Arc::clone(&shared);
        let thread = thread::Builder::new()
            .name("agentelier-agent".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap_or_else(|error| panic!("Unable to start Agent runtime: {error}"));
                debug!("Agent 后台线程已启动");
                tokio::task::LocalSet::new().block_on(
                    &runtime,
                    run_worker(thread_shared, receiver, Arc::new(deliver)),
                );
                drop(runtime);
                debug!("Agent 后台线程已结束");
            })?;
        Ok(Self {
            shared,
            sender,
            thread: Some(thread),
        })
    }

    pub fn submit(&self, command: WorkerCommand) -> Result<(), SubmitError> {
        let mut logins = self.shared.logins();
        if self.shared.shutdown.is_cancelled() {
            return Err(SubmitError::Closed);
        }
        if let WorkerCommand::Reply { operation_id, .. } = &command {
            let id = *operation_id;
            let mut replies = self.shared.replies();
            let Entry::Vacant(entry) = replies.entry(id) else {
                return Err(SubmitError::DuplicateOperation);
            };
            entry.insert(CancellationToken::new());
            if self.sender.send(command).is_err() {
                replies.remove(&id);
                return Err(SubmitError::Closed);
            }
            return Ok(());
        }
        if let WorkerCommand::Login { operation_id, .. } = &command {
            let operation_id = *operation_id;
            let Entry::Vacant(entry) = logins.entry(operation_id) else {
                return Err(SubmitError::DuplicateOperation);
            };
            entry.insert(LoginSignal {
                cancellation: CancellationToken::new(),
                running: false,
            });
            if self.sender.send(command).is_err() {
                logins.remove(&operation_id);
                return Err(SubmitError::Closed);
            }
            return Ok(());
        }
        self.sender.send(command).map_err(|_| SubmitError::Closed)
    }

    pub fn stop_reply(&self, operation_id: u64) -> bool {
        let replies = self.shared.replies();
        if let Some(signal) = replies.get(&operation_id)
            && !signal.is_cancelled()
        {
            signal.cancel();
            debug!(operation_id, "已向回复任务发送停止请求");
            return true;
        }
        false
    }

    pub fn cancel_login(&self, operation_id: u64) -> bool {
        let logins = self.shared.logins();
        let Some(signal) = logins.get(&operation_id) else {
            return false;
        };
        if signal.running {
            return self.shared.agent.cancel_login(operation_id);
        }
        if signal.cancellation.is_cancelled() {
            return false;
        }
        signal.cancellation.cancel();
        true
    }

    pub fn begin_close(&self) {
        let _submissions = self.shared.logins();
        self.shared.shutdown.cancel();
    }

    pub fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    pub fn join(mut self) {
        self.close_and_join();
    }

    fn close_and_join(&mut self) {
        if let Some(thread) = self.thread.take() {
            self.begin_close();
            assert!(thread.join().is_ok(), "Agent background thread panicked");
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.close_and_join();
    }
}

async fn run_worker(
    shared: Arc<Shared>,
    mut receiver: mpsc::UnboundedReceiver<WorkerCommand>,
    deliver: Deliver,
) {
    let mut tasks = JoinSet::new();
    loop {
        tokio::select! {
            biased;
            () = shared.shutdown.cancelled() => break,
            Some(joined) = tasks.join_next(), if !tasks.is_empty() => {
                joined.unwrap_or_else(|reason| panic!("Agent worker task failed: {reason}"));
            }
            command = receiver.recv() => {
                let Some(command) = command else { break };
                dispatch(command, &shared, &deliver, &mut tasks);
            }
        }
    }
    receiver.close();
    shared.agent.cancel_active_login();
    while let Ok(command) = receiver.try_recv() {
        if let WorkerCommand::AccessCredential(reply) = command {
            drop(reply.send(Err(WorkerAccessError::Closed)));
        }
    }
    while let Some(joined) = tasks.join_next().await {
        joined
            .unwrap_or_else(|reason| panic!("Agent worker task failed during shutdown: {reason}"));
    }
    shared.logins().clear();
    shared.replies().clear();
}

fn dispatch(
    command: WorkerCommand,
    shared: &Arc<Shared>,
    deliver: &Deliver,
    tasks: &mut JoinSet<()>,
) {
    let deliver = Arc::clone(deliver);
    match command {
        WorkerCommand::Reply {
            operation_id,
            session,
        } => {
            let signal = shared
                .replies()
                .get(&operation_id)
                .cloned()
                .unwrap_or_else(|| panic!("Queued reply {operation_id} lost its signal"));
            let shared = Arc::clone(shared);
            tasks.spawn_local(async move {
                let before = shared.agent.account_state();
                let session_id = session.id;
                let mut assistant = String::new();
                let report = |body: &str| deliver(WorkerEvent::ChatProgress {
                    session_id,
                    operation_id,
                    assistant: body.to_owned(),
                });
                let result = tokio::select! {
                    biased;
                    () = shared.shutdown.cancelled() => return,
                    () = signal.cancelled() => ResponseResult::Stopped,
                    result = shared.agent.reply(operation_id, session, &mut assistant, report) => match result {
                        Ok(items) => ResponseResult::Completed(items),
                        Err(reason) => ResponseResult::Failed(reason),
                    },
                };
                shared.replies().remove(&operation_id);
                let after = shared.agent.account_state();
                if before != after {
                    deliver(WorkerEvent::AccountChanged(after));
                }
                deliver(WorkerEvent::ChatFinished {
                    session_id,
                    operation_id,
                    assistant,
                    result,
                });
            });
        }
        WorkerCommand::NameSession {
            session_id,
            operation_id,
            model,
            first_message,
        } => {
            let shared = Arc::clone(shared);
            tasks.spawn_local(async move {
                debug!(operation_id, %session_id, model, "开始生成会话名称");
                let before = shared.agent.account_state();
                let result = tokio::select! {
                    biased;
                    () = shared.shutdown.cancelled() => {
                        debug!(operation_id, %session_id, "应用关闭，取消会话命名");
                        return;
                    }
                    result = shared.agent.name_session(&model, &first_message) => result,
                };
                let after = shared.agent.account_state();
                if before != after {
                    deliver(WorkerEvent::AccountChanged(after));
                }
                debug!(operation_id, %session_id, success = result.is_ok(), "会话命名请求已结束");
                deliver(WorkerEvent::SessionNamed {
                    session_id,
                    operation_id,
                    result,
                });
            });
        }
        WorkerCommand::LoadModels => {
            let shared = Arc::clone(shared);
            tasks.spawn_local(async move {
                let before = shared.agent.account_state();
                tokio::select! {
                    () = shared.shutdown.cancelled() => (),
                    result = shared.agent.load_models() => {
                        let after = shared.agent.account_state();
                        if before != after {
                            deliver(WorkerEvent::AccountChanged(after));
                        }
                        deliver(WorkerEvent::ModelsLoaded(result));
                    }
                }
            });
        }
        WorkerCommand::Restore(directory) => {
            let agent = shared.agent.clone();
            tasks.spawn_blocking(move || deliver(WorkerEvent::Restored(agent.restore(directory))));
        }
        WorkerCommand::Login {
            operation_id,
            directory,
        } => {
            let attempt = {
                let mut logins = shared.logins();
                let signal = logins
                    .get_mut(&operation_id)
                    .unwrap_or_else(|| panic!("Queued login lost its signal"));
                let attempt = shared.agent.begin_login_with_signal(
                    operation_id,
                    directory,
                    signal.cancellation.clone(),
                );
                signal.running = attempt.is_ok();
                attempt
            };
            let shared = Arc::clone(shared);
            tasks.spawn(async move {
                let result = match attempt {
                    Ok(attempt) => {
                        attempt
                            .run(|url| {
                                deliver(WorkerEvent::AuthorizationLink {
                                    operation_id,
                                    url: url.to_owned(),
                                });
                            })
                            .await
                    }
                    Err(reason) => Err(reason),
                };
                shared.logins().remove(&operation_id);
                if let Ok(summary) = &result {
                    deliver(WorkerEvent::AccountChanged(AccountState::SignedIn(
                        summary.clone(),
                    )));
                }
                deliver(WorkerEvent::LoginFinished {
                    operation_id,
                    result: result.map(drop),
                });
            });
        }
        WorkerCommand::AccessCredential(reply) => {
            let shared = Arc::clone(shared);
            tasks.spawn(async move {
                let before = shared.agent.account_state();
                let result = tokio::select! {
                    biased;
                    () = shared.shutdown.cancelled() => Err(WorkerAccessError::Closed),
                    result = shared.agent.access_credential() => result.map_err(WorkerAccessError::Access),
                };
                let after = shared.agent.account_state();
                if before != after {
                    deliver(WorkerEvent::AccountChanged(after));
                }
                drop(reply.send(result));
            });
        }
    }
}
