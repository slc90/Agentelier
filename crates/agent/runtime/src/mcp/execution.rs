use super::{
    McpServers, ServerConfig,
    connection::{Attempt, Capabilities, ConnectionState, Discovery},
    find_server,
};
use agentelier_agent_turns::McpToolTarget;
use rmcp::{
    Peer, RoleClient,
    model::{
        CallToolRequestParams, CallToolResult, GetPromptRequestParams, JsonObject,
        ReadResourceRequestParams,
    },
    service::ServiceError,
};
use serde_json::{Value, json};
use std::{collections::HashMap, future::Future, time::Duration};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);
const TOOL_NAME_SUFFIX_LIMIT: usize = 10;

pub(super) struct ActivePeer {
    peer: Peer<RoleClient>,
    cancel: CancellationToken,
}

pub(crate) enum RequestError {
    Cancelled,
    Failed(String),
}

impl ActivePeer {
    pub(super) async fn request<T>(
        &self,
        operation: impl Future<Output = Result<T, ServiceError>>,
        cancel: &CancellationToken,
    ) -> Result<T, RequestError> {
        tokio::select! {
            biased;
            () = cancel.cancelled() => Err(RequestError::Cancelled),
            () = self.cancel.cancelled() => Err(RequestError::Failed("MCP 连接已停止。".to_owned())),
            result = tokio::time::timeout(REQUEST_TIMEOUT, operation) => match result {
                Ok(Ok(value)) => Ok(value),
                Ok(Err(error)) => Err(RequestError::Failed(format!("MCP 请求失败：{error}"))),
                Err(_) => Err(RequestError::Failed("MCP 请求超时。".to_owned())),
            },
        }
    }
}

impl McpServers {
    pub(crate) fn append_tool_declarations(
        &self,
        declarations: &mut Vec<Value>,
    ) -> HashMap<String, McpToolTarget> {
        let registry = self.registry();
        let mut targets = HashMap::new();
        let Ok(configs) = &registry.configs else {
            return targets;
        };
        for config in configs {
            let Some(attempt) = registry.connections.attempts.get(&config.id) else {
                continue;
            };
            let ConnectionState::Connected(catalog) = &attempt.state else {
                continue;
            };
            let Discovery::Ready(tools) = &catalog.tools else {
                continue;
            };
            if attempt.cancel.is_cancelled() || catalog.peer.is_transport_closed() {
                continue;
            }
            for (index, tool) in tools.iter().enumerate() {
                let suffix = tool
                    .name
                    .chars()
                    .take(TOOL_NAME_SUFFIX_LIMIT)
                    .map(|ch| {
                        if ch.is_ascii_alphanumeric() || ch == '-' {
                            ch
                        } else {
                            '_'
                        }
                    })
                    .collect::<String>();
                let name = format!("mcp_{}_{index:x}_{suffix}", config.id.simple());
                let description = format!(
                    "MCP server {} ({}), tool {}. {}",
                    config.name,
                    config.id,
                    tool.name,
                    tool.description.as_deref().unwrap_or_default(),
                );
                declarations.push(json!({
                    "type": "function", "name": name, "description": description,
                    "strict": false, "parameters": tool.input_schema.as_ref(),
                }));
                targets.insert(
                    name,
                    McpToolTarget {
                        server_id: config.id,
                        generation: attempt.generation,
                        tool: tool.name.to_string(),
                    },
                );
            }
        }
        targets
    }

    pub(crate) async fn call_tool(
        &self,
        target: McpToolTarget,
        arguments: JsonObject,
        cancel: &CancellationToken,
    ) -> Result<(String, CallToolResult), RequestError> {
        let (server, peer) = {
            let registry = self.registry();
            let config = registry
                .configs
                .as_ref()
                .ok()
                .and_then(|configs| configs.iter().find(|config| config.id == target.server_id))
                .ok_or_else(|| {
                    RequestError::Failed(format!(
                        "MCP 服务器 {} 已删除或无法读取。",
                        target.server_id
                    ))
                })?;
            let attempt = registry
                .connections
                .attempts
                .get(&target.server_id)
                .filter(|attempt| attempt.generation == target.generation);
            let (attempt, catalog) = connected(config, attempt)?;
            let Discovery::Ready(tools) = &catalog.tools else {
                return Err(RequestError::Failed(format!(
                    "服务器 {} 的工具目录当前不可用。",
                    config.name
                )));
            };
            if !tools.iter().any(|tool| tool.name == target.tool) {
                return Err(RequestError::Failed(format!(
                    "服务器 {} 已无工具 {}。",
                    config.name, target.tool
                )));
            }
            (
                config.name.clone(),
                ActivePeer {
                    peer: catalog.peer.clone(),
                    cancel: attempt.cancel.clone(),
                },
            )
        };
        let parameters = CallToolRequestParams::new(target.tool).with_arguments(arguments);
        let result = peer
            .request(peer.peer.call_tool(parameters), cancel)
            .await?;
        Ok((server, result))
    }
}

impl McpServers {
    pub(crate) fn list_resources(&self, server: &str) -> Result<Value, RequestError> {
        let registry = self.registry();
        let configs = registry
            .configs
            .as_ref()
            .map_err(|error| RequestError::Failed(error.clone()))?;
        let config = &configs[find_server(configs, server).map_err(RequestError::Failed)?];
        let (_, catalog) = connected(config, registry.connections.attempts.get(&config.id))?;
        let resources = discovered(&catalog.resources, "资源")?;
        let resources: Vec<_> = resources
            .iter()
            .map(|resource| {
                json!({
                    "name": resource.name, "uri": resource.uri, "description": resource.description,
                })
            })
            .collect();
        Ok(json!({"server_id": config.id, "server": config.name, "resources": resources}))
    }

    pub(crate) async fn read_resource(
        &self,
        server_id: Uuid,
        uri: String,
        cancel: &CancellationToken,
    ) -> Result<Value, RequestError> {
        let (name, peer) = self.lookup_capability(server_id, |catalog| {
            let resources = discovered(&catalog.resources, "资源")?;
            if !resources.iter().any(|resource| resource.uri == uri) {
                return Err(RequestError::Failed(format!("资源目录没有 URI {uri}。")));
            }
            Ok(())
        })?;
        let parameters = ReadResourceRequestParams::new(uri.clone());
        let result = peer
            .request(peer.peer.read_resource(parameters), cancel)
            .await?;
        Ok(json!({"server_id": server_id, "server": name, "uri": uri, "result": result}))
    }

    fn lookup_capability(
        &self,
        server_id: Uuid,
        validate: impl FnOnce(&Capabilities) -> Result<(), RequestError>,
    ) -> Result<(String, ActivePeer), RequestError> {
        let registry = self.registry();
        let configs = registry
            .configs
            .as_ref()
            .map_err(|error| RequestError::Failed(error.clone()))?;
        let config = configs
            .iter()
            .find(|config| config.id == server_id)
            .ok_or_else(|| RequestError::Failed(format!("MCP 服务器 {server_id} 已删除。")))?;
        let (attempt, catalog) = connected(config, registry.connections.attempts.get(&server_id))?;
        validate(catalog)?;
        Ok((
            config.name.clone(),
            ActivePeer {
                peer: catalog.peer.clone(),
                cancel: attempt.cancel.clone(),
            },
        ))
    }
}

impl McpServers {
    pub(crate) fn list_prompts(&self, server: &str) -> Result<Value, RequestError> {
        let registry = self.registry();
        let configs = registry
            .configs
            .as_ref()
            .map_err(|error| RequestError::Failed(error.clone()))?;
        let config = &configs[find_server(configs, server).map_err(RequestError::Failed)?];
        let (_, catalog) = connected(config, registry.connections.attempts.get(&config.id))?;
        let prompts = discovered(&catalog.prompts, "提示词模板")?;
        let prompts: Vec<_> = prompts.iter().map(|prompt| json!({
            "name": prompt.name, "description": prompt.description, "arguments": prompt.arguments,
        })).collect();
        Ok(json!({"server_id": config.id, "server": config.name, "prompts": prompts}))
    }

    pub(crate) async fn get_prompt(
        &self,
        server_id: Uuid,
        name: String,
        arguments: JsonObject,
        cancel: &CancellationToken,
    ) -> Result<Value, RequestError> {
        let (server, peer) = self.lookup_capability(server_id, |catalog| {
            let prompts = discovered(&catalog.prompts, "提示词模板")?;
            let prompt = prompts
                .iter()
                .find(|prompt| prompt.name == name)
                .ok_or_else(|| RequestError::Failed(format!("提示词模板目录中找不到 {name}。")))?;
            for argument in prompt.arguments.iter().flatten() {
                if argument.required == Some(true) && !arguments.contains_key(&argument.name) {
                    return Err(RequestError::Failed(format!(
                        "提示词模板 {name} 缺少必填参数 {}。",
                        argument.name
                    )));
                }
            }
            Ok(())
        })?;
        let parameters = GetPromptRequestParams::new(name.clone()).with_arguments(arguments);
        let result = peer
            .request(peer.peer.get_prompt(parameters), cancel)
            .await?;
        Ok(json!({"server_id": server_id, "server": server, "prompt": name, "result": result}))
    }
}

fn discovered<'a, T>(catalog: &'a Discovery<T>, name: &str) -> Result<&'a [T], RequestError> {
    match catalog {
        Discovery::Loading => Err(RequestError::Failed(format!("MCP {name}目录仍在发现中。"))),
        Discovery::Failed(reason) => Err(RequestError::Failed(reason.clone())),
        Discovery::Ready(items) => Ok(items),
    }
}

fn connected<'a>(
    config: &ServerConfig,
    attempt: Option<&'a Attempt>,
) -> Result<(&'a Attempt, &'a super::connection::Capabilities), RequestError> {
    if let Some(attempt) = attempt
        && !attempt.cancel.is_cancelled()
        && let ConnectionState::Connected(catalog) = &attempt.state
        && !catalog.peer.is_transport_closed()
    {
        return Ok((attempt, catalog));
    }
    if let Some(Attempt {
        state: ConnectionState::Failed(reason),
        ..
    }) = attempt
    {
        return Err(RequestError::Failed(reason.clone()));
    }
    Err(RequestError::Failed(format!(
        "MCP 服务器 {} 的目标连接当前不可用。",
        config.name
    )))
}
