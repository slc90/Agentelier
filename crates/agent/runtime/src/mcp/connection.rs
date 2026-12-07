use super::{McpServers, ServerConfig, TransportConfig};
use process_wrap::tokio::{CommandWrap, CreationFlags, JobObject, KillOnDrop};
use rmcp::transport::streamable_http_client::{
    StreamableHttpClientTransport, StreamableHttpClientTransportConfig,
};
use rmcp::{
    RoleClient, ServiceExt, model::Tool, service::RunningService, transport::TokioChildProcess,
};
use serde_json::{Value, json};
use std::{collections::HashMap, process::Stdio, sync::Arc, time::Duration};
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

pub(super) enum ConnectionState {
    Connecting,
    Connected(Discovery<Tool>),
    Failed(String),
}

impl ConnectionState {
    pub(super) fn summary(&self) -> Value {
        match self {
            Self::Connecting => json!({"status": "connecting"}),
            Self::Connected(tools) => {
                let tools = match tools {
                    Discovery::Loading => json!({"status": "loading"}),
                    Discovery::Ready(tools) => json!({
                        "status": "ready", "count": tools.len(),
                        "names": tools.iter().map(|tool| &tool.name).collect::<Vec<_>>(),
                    }),
                    Discovery::Failed(error) => json!({"status": "failed", "reason": error}),
                };
                json!({"status": "connected", "tools": tools})
            }
            Self::Failed(reason) => json!({"status": "failed", "reason": reason}),
        }
    }
}

type Readiness = Result<Value, String>;

pub(super) struct Attempt {
    generation: Uuid,
    cancel: CancellationToken,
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
            if let Err(error) = run(&servers, config, generation, cancel, &ready_tx).await {
                if servers.update_connection(id, generation, ConnectionState::Failed(error.clone()))
                {
                    tracing::error!(server_id = %id, %error, "MCP 连接失败");
                }
                ready_tx.send_replace(Some(Err(error)));
            }
        });
        Ok(ready)
    }

    pub(super) fn stop(&mut self, id: Uuid) -> Option<Attempt> {
        let attempt = self.attempts.remove(&id)?;
        attempt.cancel.cancel();
        Some(attempt)
    }

    pub(super) fn update(&mut self, id: Uuid, generation: Uuid, state: ConnectionState) -> bool {
        if let Some(attempt) = self.attempts.get_mut(&id)
            && attempt.generation == generation
            && !attempt.cancel.is_cancelled()
        {
            attempt.state = state;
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
) -> Result<(), String> {
    let service = tokio::time::timeout(
        INITIALIZATION_TIMEOUT,
        connect(&config.transport, cancel.clone()),
    )
    .await
    .map_err(|_| "MCP 初始化超时。".to_owned())??;
    let id = config.id;
    if servers.update_connection(
        id,
        generation,
        ConnectionState::Connected(Discovery::Loading),
    ) {
        tracing::info!(server_id = %id, "已连接 MCP 服务器");
        let tools = tokio::select! {
            biased;
            () = cancel.cancelled() => None,
            tools = discover_tools(&service) => Some(tools),
        };
        if let Some(tools) = tools {
            let state = ConnectionState::Connected(tools);
            let summary = state.summary();
            if servers.update_connection(id, generation, state) {
                ready.send_replace(Some(Ok(json!({
                    "id": id, "name": config.name, "enabled": true, "connection": summary,
                }))));
            }
        }
    }
    let reason = service
        .waiting()
        .await
        .unwrap_or_else(|error| panic!("MCP protocol task failed: {error}"));
    if cancel.is_cancelled() {
        return Ok(());
    }
    Err(format!("MCP 连接已关闭：{reason:?}"))
}

async fn connect(
    transport: &TransportConfig,
    cancel: CancellationToken,
) -> Result<RunningService<RoleClient, ()>, String> {
    match transport {
        TransportConfig::Stdio { command, args } => {
            let transport = stdio_transport(command, args)?;
            ().serve_with_ct(transport, cancel).await
        }
        TransportConfig::StreamableHttp { endpoint } => {
            let config = StreamableHttpClientTransportConfig::with_uri(endpoint.as_str())
                .reinit_on_expired_session(false);
            let transport = StreamableHttpClientTransport::from_config(config);
            ().serve_with_ct(transport, cancel).await
        }
    }
    .map_err(|error| format!("MCP 初始化失败：{error}"))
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

async fn discover_tools(service: &RunningService<RoleClient, ()>) -> Discovery<Tool> {
    if service
        .peer_info()
        .is_none_or(|info| info.capabilities.tools.is_none())
    {
        return Discovery::Ready(Vec::new());
    }
    match tokio::time::timeout(DISCOVERY_TIMEOUT, service.list_all_tools()).await {
        Ok(Ok(tools)) => Discovery::Ready(tools),
        Ok(Err(error)) => Discovery::Failed(format!("无法发现 MCP 工具：{error}")),
        Err(_) => Discovery::Failed("发现 MCP 工具超时。".to_owned()),
    }
}
