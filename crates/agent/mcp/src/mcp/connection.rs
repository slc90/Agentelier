use super::{
    McpServers, ServerConfig, TransportConfig,
    http::HttpClient,
    response::{HttpError, ResponseFailure, ResponseGuard, http_error, request_error},
};
use process_wrap::tokio::{CommandWrap, CreationFlags, JobObject, KillOnDrop};
use reqwest::StatusCode;
use rmcp::transport::streamable_http_client::{
    StreamableHttpClientTransport, StreamableHttpClientTransportConfig,
};
use rmcp::{
    ClientHandler, Peer, RoleClient, ServiceExt,
    model::{Prompt, Resource, ServerCapabilities, Tool},
    service::{ClientInitializeError, NotificationContext, RunningService, ServiceError},
    transport::TokioChildProcess,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    future::Future,
    process::Stdio,
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::{sync::watch, task::JoinSet};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

const INITIALIZATION_TIMEOUT: Duration = Duration::from_secs(30);
const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(30);

pub(super) enum Discovery<T> {
    Loading,
    Ready(Vec<T>),
    Failed(String),
}

pub(super) struct Capabilities {
    pub(super) peer: Peer<RoleClient>,
    pub(super) guard: ResponseGuard,
    tool_version: watch::Receiver<Uuid>,
    pub(super) tools: Discovery<Tool>,
    pub(super) declarations: OnceLock<Vec<super::declarations::Declaration>>,
    pub(super) resources: Discovery<Resource>,
    pub(super) prompts: Discovery<Prompt>,
}

impl Capabilities {
    fn new(
        peer: Peer<RoleClient>,
        guard: ResponseGuard,
        advertised: &ServerCapabilities,
        tool_version: watch::Receiver<Uuid>,
    ) -> Self {
        Self {
            peer,
            guard,
            tool_version,
            declarations: OnceLock::new(),
            tools: Discovery::initial(advertised.tools.is_some()),
            resources: Discovery::initial(advertised.resources.is_some()),
            prompts: Discovery::initial(advertised.prompts.is_some()),
        }
    }

    pub(super) fn tool_generation(&self) -> Option<Uuid> {
        // A notification can arrive before the discovery task gets polled again.
        let version = self.tool_version.borrow();
        (!version.has_changed()).then_some(*version)
    }
}

struct Client {
    tools_changed: watch::Sender<Uuid>,
}

impl ClientHandler for Client {
    async fn on_tool_list_changed(&self, _: NotificationContext<RoleClient>) {
        self.tools_changed.send_replace(Uuid::new_v4());
    }
}

impl<T> Discovery<T> {
    fn initial(supported: bool) -> Self {
        if supported {
            Self::Loading
        } else {
            Self::Ready(Vec::new())
        }
    }
}

pub(super) enum ConnectionState {
    Connecting,
    Connected(Box<Capabilities>),
    Failed(ConnectionFailure),
}

#[derive(Clone)]
pub(super) struct ConnectionFailure {
    pub(super) reason: String,
    retry: bool,
}

impl ConnectionFailure {
    pub(super) fn permanent(reason: String) -> Self {
        Self {
            reason,
            retry: false,
        }
    }

    pub(super) fn http(http: &HttpError) -> Self {
        let retry = match http {
            HttpError::Client(source) => source.is_timeout() || source.is_connect(),
            HttpError::HttpStatus(status) => matches!(
                StatusCode::from_u16(status.status),
                Ok(StatusCode::INTERNAL_SERVER_ERROR
                    | StatusCode::BAD_GATEWAY
                    | StatusCode::SERVICE_UNAVAILABLE
                    | StatusCode::GATEWAY_TIMEOUT)
            ),
            _ => false,
        };
        let mut reason = format!("MCP 初始化失败：{}", http_error(http));
        if retry {
            reason.push_str(" 后续聊天轮次将重试连接。");
        }
        Self { reason, retry }
    }

    fn initialization(error: ClientInitializeError) -> Self {
        if matches!(
            error,
            ClientInitializeError::ExpectedInitResponse(_)
                | ClientInitializeError::ExpectedInitResult(_)
                | ClientInitializeError::ConflictInitResponseId(..)
        ) {
            return Self::permanent(ResponseFailure::Malformed.message().to_owned());
        }
        Self::permanent(format!("MCP 初始化失败：{error}"))
    }
}

type Readiness = Result<Value, String>;

pub(super) struct Attempt {
    pub(super) generation: Uuid,
    pub(super) cancel: CancellationToken,
    pub(super) done: CancellationToken,
    pub(super) state: ConnectionState,
    ready: watch::Receiver<Option<Readiness>>,
}

#[derive(Default)]
pub(super) struct Connections {
    pub(super) attempts: HashMap<Uuid, Attempt>,
    jobs: JoinSet<()>,
    shutdown: CancellationToken,
}

impl Connections {
    pub(super) fn retry_pending(
        &mut self,
        servers: &Arc<McpServers>,
        configs: &[ServerConfig],
    ) -> Vec<watch::Receiver<Option<Readiness>>> {
        let mut waiting = Vec::new();
        if self.shutdown.is_cancelled() {
            return waiting;
        }
        for config in configs {
            if let Some(attempt) = self.attempts.get(&config.id)
                && let ConnectionState::Failed(failure) = &attempt.state
                && failure.retry
            {
                tracing::debug!(server_id = %config.id, "新轮次重试 MCP 连接");
                waiting.push(self.spawn(Arc::clone(servers), config.clone()));
            }
        }
        waiting
    }

    pub(super) fn start(
        &mut self,
        servers: Arc<McpServers>,
        config: ServerConfig,
    ) -> Result<watch::Receiver<Option<Readiness>>, String> {
        if self.shutdown.is_cancelled() {
            return Err("Agent 正在关闭。".to_owned());
        }
        if let Some(attempt) = self.attempts.get(&config.id)
            && !matches!(attempt.state, ConnectionState::Failed(_))
        {
            return Ok(attempt.ready.clone());
        }
        Ok(self.spawn(servers, config))
    }

    fn spawn(
        &mut self,
        servers: Arc<McpServers>,
        config: ServerConfig,
    ) -> watch::Receiver<Option<Readiness>> {
        reap(&mut self.jobs);
        let generation = Uuid::new_v4();
        let cancel = self.shutdown.child_token();
        let done = CancellationToken::new();
        let (ready_tx, ready) = watch::channel(None);
        self.attempts.insert(
            config.id,
            Attempt {
                generation,
                cancel: cancel.clone(),
                done: done.clone(),
                state: ConnectionState::Connecting,
                ready: ready.clone(),
            },
        );
        tracing::info!(server_id = %config.id, name = %config.name, "开始连接 MCP 服务器");
        self.jobs.spawn(async move {
            let _done = done.drop_guard();
            let id = config.id;
            if let Err(failure) = run(&servers, config, generation, cancel, &ready_tx).await {
                let error = failure.reason.clone();
                if servers
                    .update_connection(id, generation, |state| {
                        *state = ConnectionState::Failed(failure)
                    })
                    .is_some()
                {
                    tracing::error!(server_id = %id, %error, "MCP 连接失败");
                }
                ready_tx.send_replace(Some(Err(error)));
            }
        });
        ready
    }

    pub(super) fn stop(&mut self, id: Uuid) -> Option<Attempt> {
        let attempt = self.attempts.remove(&id)?;
        attempt.cancel.cancel();
        Some(attempt)
    }

    pub(super) fn update(
        &mut self,
        id: Uuid,
        generation: Uuid,
        change: impl FnOnce(&mut ConnectionState),
    ) -> bool {
        if let Some(attempt) = self.attempts.get_mut(&id)
            && attempt.generation == generation
            && !attempt.cancel.is_cancelled()
        {
            change(&mut attempt.state);
            return true;
        }
        false
    }

    pub(super) fn stop_all(&self) {
        self.shutdown.cancel();
    }

    pub(super) fn take_jobs(&mut self) -> JoinSet<()> {
        std::mem::take(&mut self.jobs)
    }
}

pub(super) async fn wait_ready(
    mut ready: watch::Receiver<Option<Readiness>>,
    cancel: &CancellationToken,
) -> Readiness {
    tokio::select! {
        biased;
        () = cancel.cancelled() => Err("已停止等待 MCP 服务器启用结果。".to_owned()),
        result = ready.wait_for(Option::is_some) => {
            result.map_err(|_| "MCP 连接已停止。".to_owned())?
                .clone().unwrap_or_else(|| panic!("MCP readiness predicate returned without a result"))
        },
    }
}

fn reap(jobs: &mut JoinSet<()>) {
    while let Some(result) = jobs.try_join_next() {
        result.unwrap_or_else(|error| panic!("MCP connection task failed: {error}"));
    }
}

async fn run(
    servers: &McpServers,
    config: ServerConfig,
    generation: Uuid,
    cancel: CancellationToken,
    ready: &watch::Sender<Option<Readiness>>,
) -> Result<(), ConnectionFailure> {
    let guard = ResponseGuard::new(&cancel);
    let (tools_changed, changes) = watch::channel(generation);
    let initialize = connect(&config.transport, &guard, Client { tools_changed });
    let result = tokio::select! {
        biased;
        () = cancel.cancelled() => return Ok(()),
        result = tokio::time::timeout(INITIALIZATION_TIMEOUT, initialize) => result,
    };
    if let Some(failure) = guard.failure.get() {
        return Err(failure.clone());
    }
    let service = result.map_err(|_| ConnectionFailure {
        reason: "MCP 初始化超时。".to_owned(),
        retry: matches!(config.transport, TransportConfig::StreamableHttp { .. }),
    })??;
    let id = config.id;
    let peer = service.peer().clone();
    let advertised = peer
        .peer_info()
        .unwrap_or_else(|| panic!("MCP initialized without peer information"));
    let capabilities = Capabilities::new(
        peer.clone(),
        guard.clone(),
        &advertised.capabilities,
        changes.clone(),
    );
    let mut waiting = std::pin::pin!(service.waiting());
    let active = servers
        .update_connection(id, generation, |state| {
            *state = ConnectionState::Connected(Box::new(capabilities));
        })
        .is_some();
    if active {
        tracing::info!(server_id = %id, "已连接 MCP 服务器");
    }
    let reason = tokio::select! {
        biased;
        result = &mut waiting => result,
        () = guard.stop.cancelled() => waiting.await,
        () = discover(servers, id, generation, &peer, &advertised.capabilities, ready, changes), if active => waiting.await,
    }
    .unwrap_or_else(|error| panic!("MCP protocol task failed: {error}"));
    if cancel.is_cancelled() {
        return Ok(());
    }
    if let Some(failure) = guard.failure.get() {
        return Err(failure.clone());
    }
    Err(ConnectionFailure::permanent(format!(
        "MCP 连接已关闭：{reason:?}"
    )))
}

async fn connect(
    transport: &TransportConfig,
    guard: &ResponseGuard,
    client: Client,
) -> Result<RunningService<RoleClient, Client>, ConnectionFailure> {
    match transport {
        TransportConfig::Stdio { command, args } => {
            let transport = stdio_transport(command, args).map_err(ConnectionFailure::permanent)?;
            client.serve_with_ct(transport, guard.stop.clone()).await
        }
        TransportConfig::StreamableHttp { endpoint } => {
            let config = StreamableHttpClientTransportConfig::with_uri(endpoint.as_str())
                .reinit_on_expired_session(false);
            let http = HttpClient::new(guard.clone()).map_err(|error| {
                ConnectionFailure::permanent(format!("创建 MCP HTTP 客户端失败：{error}"))
            })?;
            let transport = StreamableHttpClientTransport::with_client(http, config);
            client.serve_with_ct(transport, guard.stop.clone()).await
        }
    }
    .map_err(ConnectionFailure::initialization)
}

fn stdio_transport(
    command: &std::path::Path,
    args: &[String],
) -> Result<TokioChildProcess, String> {
    let mut process = CommandWrap::with_new(command, |process| {
        process.args(args);
    });
    process
        .wrap(KillOnDrop)
        .wrap(CreationFlags(CREATE_NO_WINDOW.0))
        .wrap(JobObject);
    TokioChildProcess::builder(process)
        .stderr(Stdio::null())
        .spawn()
        .map(|(transport, _)| transport)
        .map_err(|error| format!("启动 MCP 程序失败：{error}"))
}

async fn discover(
    servers: &McpServers,
    id: Uuid,
    generation: Uuid,
    service: &Peer<RoleClient>,
    advertised: &ServerCapabilities,
    ready: &watch::Sender<Option<Readiness>>,
    mut changes: watch::Receiver<Uuid>,
) {
    let tools = async {
        loop {
            let tools = discover_list("工具", advertised.tools.is_some(), async {
                loop {
                    changes.borrow_and_update();
                    let result = service.list_all_tools().await;
                    // Discard a list invalidated during pagination within the original timeout.
                    if !matches!(changes.has_changed(), Ok(true)) {
                        break result;
                    }
                }
            })
            .await;
            let Some(server) = servers.update_connection(id, generation, |state| {
                let catalog = connected(state);
                catalog.tool_version = changes.clone();
                catalog.tools = tools;
            }) else {
                return;
            };
            ready.send_replace(Some(Ok(json!(server))));
            if advertised.tools.is_none() || changes.changed().await.is_err() {
                return;
            }
            ready.send_replace(None);
            if servers
                .update_connection(id, generation, |state| {
                    let catalog = connected(state);
                    catalog.tools = Discovery::Loading;
                    catalog.declarations.take();
                })
                .is_none()
            {
                return;
            }
        }
    };
    let resources = async {
        if advertised.resources.is_some() {
            let resources = discover_list("资源", true, service.list_all_resources()).await;
            servers.update_connection(id, generation, |state| {
                connected(state).resources = resources;
            });
        }
    };
    let prompts = async {
        if advertised.prompts.is_some() {
            let prompts = discover_list("提示词模板", true, service.list_all_prompts()).await;
            servers.update_connection(id, generation, |state| {
                connected(state).prompts = prompts;
            });
        }
    };
    tokio::join!(tools, resources, prompts);
}

fn connected(state: &mut ConnectionState) -> &mut Capabilities {
    let ConnectionState::Connected(catalog) = state else {
        panic!("MCP discovery updated a connection that was not initialized");
    };
    catalog
}

async fn discover_list<T>(
    category: &str,
    supported: bool,
    request: impl Future<Output = Result<Vec<T>, ServiceError>>,
) -> Discovery<T> {
    if !supported {
        return Discovery::Ready(Vec::new());
    }
    match tokio::time::timeout(DISCOVERY_TIMEOUT, request).await {
        Ok(Ok(items)) => Discovery::Ready(items),
        Ok(Err(error)) => Discovery::Failed(format!(
            "无法发现 MCP {category}：{}",
            request_error(&error)
        )),
        Err(_) => Discovery::Failed(format!("发现 MCP {category}超时。")),
    }
}
