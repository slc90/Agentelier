use super::{
    ServerConfig, TransportConfig,
    connection::{Attempt, ConnectionState, Discovery},
};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Value, json};
use uuid::Uuid;

const DESCRIPTION_LIMIT: usize = 240;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct McpCatalog {
    pub servers: Vec<McpServer>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct McpServer {
    #[schemars(with = "String")]
    pub id: Uuid,
    pub name: String,
    pub transport: McpTransport,
    pub enabled: bool,
    pub connection: McpConnection,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum McpTransport {
    Stdio,
    StreamableHttp,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum McpConnection {
    Disabled,
    Connecting,
    Connected {
        tools: McpDirectory,
        resources: McpDirectory,
        prompts: McpDirectory,
    },
    Failed {
        reason: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum McpDirectory {
    Loading,
    Empty,
    Ready { entries: Vec<McpEntry> },
    Failed { reason: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct McpEntry {
    pub name: String,
    pub description: Option<String>,
}

impl McpDirectory {
    fn summary(&self) -> Value {
        match self {
            Self::Ready { entries } => json!({"status":"ready", "count": entries.len()}),
            _ => json!(self),
        }
    }
}

impl McpServer {
    pub(super) fn summary(&self) -> Value {
        let connection = match &self.connection {
            McpConnection::Connected {
                tools,
                resources,
                prompts,
            } => json!({
                "status":"connected", "tools":tools.summary(),
                "resources":resources.summary(), "prompts":prompts.summary(),
            }),
            other => json!(other),
        };
        json!({"id":self.id, "name":self.name, "transport":self.transport,
            "enabled":self.enabled, "connection":connection})
    }

    pub(super) fn new(config: &ServerConfig, attempt: Option<&Attempt>) -> Self {
        let transport = match config.transport {
            TransportConfig::Stdio { .. } => McpTransport::Stdio,
            TransportConfig::StreamableHttp { .. } => McpTransport::StreamableHttp,
        };
        let connection = match attempt.map(|attempt| &attempt.state) {
            None => McpConnection::Disabled,
            Some(ConnectionState::Connecting) => McpConnection::Connecting,
            Some(ConnectionState::Failed(failure)) => McpConnection::Failed {
                reason: failure.reason.clone(),
            },
            Some(ConnectionState::Connected(catalog)) => McpConnection::Connected {
                tools: directory(&catalog.tools, |tool| McpEntry {
                    name: tool.name.to_string(),
                    description: short_description(tool.description.as_deref()),
                }),
                resources: directory(&catalog.resources, |resource| McpEntry {
                    name: resource.name.clone(),
                    description: short_description(resource.description.as_deref()),
                }),
                prompts: directory(&catalog.prompts, |prompt| McpEntry {
                    name: prompt.name.clone(),
                    description: short_description(prompt.description.as_deref()),
                }),
            },
        };
        Self {
            id: config.id,
            name: config.name.clone(),
            transport,
            enabled: attempt.is_some(),
            connection,
        }
    }
}

fn short_description(text: Option<&str>) -> Option<String> {
    let line = text?.lines().map(str::trim).find(|line| !line.is_empty())?;
    Some(match line.char_indices().nth(DESCRIPTION_LIMIT) {
        Some((end, _)) => format!("{}…", line[..end].trim_end()),
        None => line.to_owned(),
    })
}

fn directory<T>(catalog: &Discovery<T>, entry: impl Fn(&T) -> McpEntry) -> McpDirectory {
    match catalog {
        Discovery::Loading => McpDirectory::Loading,
        Discovery::Ready(entries) if entries.is_empty() => McpDirectory::Empty,
        Discovery::Ready(entries) => McpDirectory::Ready {
            entries: entries.iter().map(entry).collect(),
        },
        Discovery::Failed(reason) => McpDirectory::Failed {
            reason: reason.clone(),
        },
    }
}
