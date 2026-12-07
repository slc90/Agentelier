mod connection;

use agentelier_agent_records::{read_record, temporary_record};
use connection::{Attempt, ConnectionState, Connections};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};
use tokio_util::sync::CancellationToken;
use url::Url;
use uuid::Uuid;

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct ServerConfig {
    pub(super) id: Uuid,
    pub(super) name: String,
    pub(super) transport: TransportConfig,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum TransportConfig {
    Stdio { command: PathBuf, args: Vec<String> },
    StreamableHttp { endpoint: Url },
}

impl TransportConfig {
    fn kind(&self) -> &'static str {
        match self {
            Self::Stdio { .. } => "stdio",
            Self::StreamableHttp { .. } => "streamable_http",
        }
    }

    fn validate(&self) -> Result<(), String> {
        match self {
            Self::Stdio { command, .. } if command.as_os_str().is_empty() => {
                Err("stdio 服务器需要启动程序。".to_owned())
            }
            Self::StreamableHttp { endpoint }
                if !matches!(endpoint.scheme(), "http" | "https")
                    || endpoint.host().is_none()
                    || !endpoint.username().is_empty()
                    || endpoint.password().is_some()
                    || endpoint.fragment().is_some() =>
            {
                Err("Streamable HTTP 端点必须是无凭据和片段的 HTTP(S) URL。".to_owned())
            }
            _ => Ok(()),
        }
    }
}

pub fn is_mcp_name_character(character: char) -> bool {
    character.is_alphanumeric() || matches!(character, '-' | '_')
}

impl ServerConfig {
    fn summary(&self, attempt: Option<&Attempt>) -> Value {
        let connection = attempt.map_or_else(
            || json!({"status": "disabled"}),
            |attempt| attempt.state.summary(),
        );
        json!({"id": self.id, "name": self.name, "transport": self.transport.kind(),
            "enabled": attempt.is_some(), "connection": connection})
    }
}

pub(super) struct McpServers {
    file: PathBuf,
    configs: Mutex<Result<Vec<ServerConfig>, String>>,
    connections: Mutex<Connections>,
}

impl McpServers {
    pub(super) fn new(gpt_space: &Path) -> Self {
        let file = gpt_space.join("mcp_servers.json");
        let configs = match read_record(&file) {
            Ok(configs) => Ok(configs),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(format!("读取 MCP 配置失败：{error}")),
        };
        if let Err(error) = &configs {
            tracing::error!(%error, "无法载入 MCP 服务器配置");
        }
        Self {
            file,
            configs: Mutex::new(configs),
            connections: Mutex::default(),
        }
    }

    fn configs(&self) -> MutexGuard<'_, Result<Vec<ServerConfig>, String>> {
        self.configs
            .lock()
            .unwrap_or_else(|_| panic!("MCP configuration lock was poisoned"))
    }

    fn connections(&self) -> MutexGuard<'_, Connections> {
        self.connections
            .lock()
            .unwrap_or_else(|_| panic!("MCP connection lock was poisoned"))
    }

    pub(super) fn list(&self) -> Result<Value, String> {
        let configs = self.configs();
        let configs = configs.as_ref().map_err(Clone::clone)?;
        let runtime = self.connections();
        let servers: Vec<_> = configs
            .iter()
            .map(|config| config.summary(runtime.attempts.get(&config.id)))
            .collect();
        Ok(json!({"servers": servers}))
    }

    pub(super) fn add(&self, name: String, transport: TransportConfig) -> Result<Value, String> {
        if name.is_empty()
            || !name.chars().all(is_mcp_name_character)
            || Uuid::parse_str(&name).is_ok()
        {
            return Err("名称只能包含字母、数字、连字符或下划线，并且不能是 UUID。".to_owned());
        }
        transport.validate()?;
        self.update(|configs| {
            if configs
                .iter()
                .any(|config| config.name.eq_ignore_ascii_case(&name))
            {
                return Err(format!("服务器名称 {name} 已存在。"));
            }
            let config = ServerConfig {
                id: Uuid::new_v4(),
                name,
                transport,
            };
            configs.push(config.clone());
            Ok(config)
        })
        .map(|config| {
            tracing::info!(server_id = %config.id, name = %config.name, "已登记 MCP 服务器");
            config.summary(None)
        })
    }

    pub(super) async fn delete(self: Arc<Self>, server: String) -> Result<Value, String> {
        let (config, attempt) = tokio::task::spawn_blocking(move || {
            let mut configs = self.configs();
            let mut updated = configs.as_ref().map_err(Clone::clone)?.clone();
            let index = find_server(&updated, &server)?;
            let config = updated.remove(index);
            self.save(&updated)
                .map_err(|error| format!("保存 MCP 配置失败：{error}"))?;
            let attempt = self.connections().stop(config.id);
            *configs = Ok(updated);
            Ok::<_, String>((config, attempt))
        })
        .await
        .unwrap_or_else(|error| panic!("MCP deletion did not run: {error}"))?;
        if let Some(attempt) = attempt {
            attempt.done.cancelled().await;
        }
        tracing::info!(server_id = %config.id, name = %config.name, "已删除 MCP 服务器配置");
        Ok(json!({"deleted": config.summary(None)}))
    }

    pub(super) async fn enable(
        self: &Arc<Self>,
        server: &str,
        cancel: &CancellationToken,
    ) -> Result<Value, String> {
        let ready = {
            let configs = self.configs();
            let configs = configs.as_ref().map_err(Clone::clone)?;
            let config = &configs[find_server(configs, server)?];
            self.connections().start(Arc::clone(self), config.clone())?
        };
        connection::wait_ready(ready, cancel).await
    }

    pub(super) async fn disable(&self, server: &str) -> Result<Value, String> {
        let (config, attempt) = {
            let configs = self.configs();
            let configs = configs.as_ref().map_err(Clone::clone)?;
            let config = configs[find_server(configs, server)?].clone();
            let attempt = self.connections().stop(config.id);
            (config, attempt)
        };
        let changed = attempt.is_some();
        if let Some(attempt) = attempt {
            attempt.done.cancelled().await;
        }
        tracing::info!(server_id = %config.id, name = %config.name, changed, "MCP 停用操作已完成");
        Ok(config.summary(None))
    }

    fn update_connection(&self, id: Uuid, generation: Uuid, state: ConnectionState) -> bool {
        self.connections().update(id, generation, state)
    }

    pub(super) fn stop_all(&self) {
        self.connections().stop_all();
    }

    pub(super) async fn drain(&self) {
        let mut jobs = self.connections().take_jobs();
        while let Some(result) = jobs.join_next().await {
            result.unwrap_or_else(|error| panic!("MCP connection task failed: {error}"));
        }
    }

    fn update(
        &self,
        change: impl FnOnce(&mut Vec<ServerConfig>) -> Result<ServerConfig, String>,
    ) -> Result<ServerConfig, String> {
        let mut configs = self.configs();
        let mut updated = configs.as_ref().map_err(Clone::clone)?.clone();
        let result = change(&mut updated)?;
        self.save(&updated)
            .map_err(|error| format!("保存 MCP 配置失败：{error}"))?;
        *configs = Ok(updated);
        Ok(result)
    }

    fn save(&self, configs: &[ServerConfig]) -> io::Result<()> {
        let directory = self
            .file
            .parent()
            .unwrap_or_else(|| panic!("MCP settings must have a parent directory"));
        fs::create_dir_all(directory)?;
        temporary_record(directory, &configs)?.persist(&self.file)?;
        Ok(())
    }
}

fn find_server(configs: &[ServerConfig], target: &str) -> Result<usize, String> {
    let id = Uuid::parse_str(target).ok();
    configs
        .iter()
        .position(|config| Some(config.id) == id || config.name.eq_ignore_ascii_case(target))
        .ok_or_else(|| format!("找不到 MCP 服务器 {target}，请使用目录中的完整名称或标识。"))
}
