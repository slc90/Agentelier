use agentelier_agent_records::{read_record, temporary_record};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};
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
    fn summary(&self) -> Value {
        json!({"id": self.id, "name": self.name, "transport": self.transport.kind(), "enabled": false})
    }
}

pub(super) struct McpServers {
    file: PathBuf,
    configs: Mutex<Result<Vec<ServerConfig>, String>>,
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
        }
    }

    fn configs(&self) -> MutexGuard<'_, Result<Vec<ServerConfig>, String>> {
        self.configs
            .lock()
            .unwrap_or_else(|_| panic!("MCP configuration lock was poisoned"))
    }

    pub(super) fn list(&self) -> Result<Value, String> {
        let configs = self.configs();
        let configs = configs.as_ref().map_err(Clone::clone)?;
        let servers: Vec<_> = configs.iter().map(ServerConfig::summary).collect();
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
            config.summary()
        })
    }

    pub(super) fn delete(&self, server: &str) -> Result<Value, String> {
        self.update(|configs| {
            let index = find_server(configs, server)?;
            Ok(configs.remove(index))
        })
        .map(|config| {
            tracing::info!(server_id = %config.id, name = %config.name, "已删除 MCP 服务器配置");
            json!({"deleted": config.summary()})
        })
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
