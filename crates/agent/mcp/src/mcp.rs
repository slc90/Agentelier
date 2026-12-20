mod catalog;
mod connection;
mod declarations;
mod execution;
mod http;
mod references;
mod response;
mod stdio;

pub use references::is_mcp_reference_start;

pub use execution::RequestError;

pub use catalog::{McpCatalog, McpConnection, McpDirectory, McpEntry, McpServer, McpTransport};

use agentelier_agent_records::{read_record, temporary_record};
use connection::{ConnectionState, Connections};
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
struct ServerConfig {
    id: Uuid,
    name: String,
    transport: TransportConfig,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum TransportConfig {
    Stdio { command: PathBuf, args: Vec<String> },
    StreamableHttp { endpoint: Url },
}

impl TransportConfig {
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

pub struct McpServers {
    file: PathBuf,
    registry: Mutex<Registry>,
    on_changed: Box<dyn Fn() + Send + Sync>,
}

struct Registry {
    configs: Result<Vec<ServerConfig>, String>,
    connections: Connections,
    catalog: Result<Arc<McpCatalog>, String>,
}

impl Registry {
    fn publish(&mut self, signal: &dyn Fn()) {
        self.catalog = snapshot(&self.configs, &self.connections);
        signal();
    }
}

fn snapshot(
    configs: &Result<Vec<ServerConfig>, String>,
    connections: &Connections,
) -> Result<Arc<McpCatalog>, String> {
    let servers = configs
        .as_ref()
        .map_err(Clone::clone)?
        .iter()
        .map(|config| McpServer::new(config, connections.attempts.get(&config.id)))
        .collect();
    Ok(Arc::new(McpCatalog { servers }))
}

impl McpServers {
    pub fn new(lumi_space: &Path, on_changed: impl Fn() + Send + Sync + 'static) -> Self {
        let file = lumi_space.join("mcp_servers.json");
        let configs = match read_record(&file) {
            Ok(configs) => Ok(configs),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(format!("读取 MCP 配置失败：{error}")),
        };
        if let Err(error) = &configs {
            tracing::error!(%error, "无法载入 MCP 服务器配置");
        }
        let connections = Connections::default();
        let catalog = snapshot(&configs, &connections);
        Self {
            file,
            registry: Mutex::new(Registry {
                configs,
                connections,
                catalog,
            }),
            on_changed: Box::new(on_changed),
        }
    }

    fn registry(&self) -> MutexGuard<'_, Registry> {
        self.registry
            .lock()
            .unwrap_or_else(|_| panic!("MCP server registry lock was poisoned"))
    }

    pub fn catalog(&self) -> Result<Arc<McpCatalog>, String> {
        self.registry().catalog.clone()
    }

    pub fn list(&self) -> Result<Value, String> {
        let catalog = self.catalog()?;
        Ok(json!({"servers":catalog.servers.iter().map(McpServer::summary).collect::<Vec<_>>()}))
    }

    pub fn add(&self, name: String, transport: TransportConfig) -> Result<Value, String> {
        if name.is_empty()
            || !name.chars().all(is_mcp_name_character)
            || Uuid::parse_str(&name).is_ok()
        {
            return Err("名称只能包含字母、数字、连字符或下划线，并且不能是 UUID。".to_owned());
        }
        transport.validate()?;
        let mut registry = self.registry();
        let mut updated = registry.configs.as_ref().map_err(Clone::clone)?.clone();
        if updated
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
        updated.push(config.clone());
        self.save(&updated)
            .map_err(|error| format!("保存 MCP 配置失败：{error}"))?;
        registry.configs = Ok(updated);
        registry.publish(&*self.on_changed);
        tracing::info!(server_id = %config.id, name = %config.name, "已登记 MCP 服务器");
        Ok(json!(McpServer::new(&config, None)))
    }

    pub async fn delete(self: Arc<Self>, server: String) -> Result<Value, String> {
        let (config, attempt) = tokio::task::spawn_blocking(move || {
            let mut registry = self.registry();
            let mut updated = registry.configs.as_ref().map_err(Clone::clone)?.clone();
            let index = find_server(&updated, &server)?;
            let config = updated.remove(index);
            self.save(&updated)
                .map_err(|error| format!("保存 MCP 配置失败：{error}"))?;
            let attempt = registry.connections.stop(config.id);
            registry.configs = Ok(updated);
            registry.publish(&*self.on_changed);
            Ok::<_, String>((config, attempt))
        })
        .await
        .unwrap_or_else(|error| panic!("MCP deletion did not run: {error}"))?;
        if let Some(attempt) = attempt {
            attempt.done.cancelled().await;
        }
        tracing::info!(server_id = %config.id, name = %config.name, "已删除 MCP 服务器配置");
        Ok(json!({"deleted": McpServer::new(&config, None)}))
    }

    pub async fn enable(
        self: &Arc<Self>,
        server: &str,
        cancel: &CancellationToken,
    ) -> Result<Value, String> {
        let ready = {
            let mut registry = self.registry();
            let configs = registry.configs.as_ref().map_err(Clone::clone)?;
            let config = configs[find_server(configs, server)?].clone();
            let ready = registry.connections.start(Arc::clone(self), config)?;
            registry.publish(&*self.on_changed);
            ready
        };
        connection::wait_ready(ready, cancel).await
    }

    pub async fn retry_connections(self: &Arc<Self>, cancel: &CancellationToken) {
        let waiting = {
            let mut registry = self.registry();
            let Registry {
                configs: Ok(configs),
                connections,
                ..
            } = &mut *registry
            else {
                return;
            };
            if cancel.is_cancelled() {
                return;
            }
            let waiting = connections.retry_pending(self, configs);
            if !waiting.is_empty() {
                registry.publish(&*self.on_changed);
            }
            waiting
        };
        for mut ready in waiting {
            tokio::select! {
                () = cancel.cancelled() => return,
                _ = ready.wait_for(Option::is_some) => {}
            }
        }
    }

    pub async fn disable(&self, server: &str) -> Result<Value, String> {
        let (config, attempt) = {
            let mut registry = self.registry();
            let configs = registry.configs.as_ref().map_err(Clone::clone)?;
            let config = configs[find_server(configs, server)?].clone();
            let attempt = registry.connections.stop(config.id);
            if attempt.is_some() {
                registry.publish(&*self.on_changed);
            }
            (config, attempt)
        };
        let changed = attempt.is_some();
        if let Some(attempt) = attempt {
            attempt.done.cancelled().await;
        }
        tracing::info!(server_id = %config.id, name = %config.name, changed, "MCP 停用操作已完成");
        Ok(json!(McpServer::new(&config, None)))
    }

    fn update_connection(
        &self,
        id: Uuid,
        generation: Uuid,
        change: impl FnOnce(&mut ConnectionState),
    ) -> Option<McpServer> {
        let mut registry = self.registry();
        if !registry.connections.update(id, generation, change) {
            return None;
        }
        registry.publish(&*self.on_changed);
        registry
            .catalog
            .as_ref()
            .ok()?
            .servers
            .iter()
            .find(|server| server.id == id)
            .cloned()
    }

    pub fn stop_all(&self) {
        self.registry().connections.stop_all();
    }

    pub async fn drain(&self) {
        let mut jobs = self.registry().connections.take_jobs();
        while let Some(result) = jobs.join_next().await {
            result.unwrap_or_else(|error| panic!("MCP connection task failed: {error}"));
        }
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
