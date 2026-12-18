use super::{
    McpServers, ServerConfig,
    connection::{Attempt, Capabilities, ConnectionState, Discovery},
    find_server,
    response::{ResponseGuard, request_error},
};
use agentelier_agent_turns::McpToolTarget;
use rmcp::{
    Peer, RoleClient,
    model::{
        CallToolRequestParams, CallToolResult, GetPromptRequestParams, JsonObject,
        ReadResourceRequestParams, Tool,
    },
    service::ServiceError,
};
use serde_json::{Value, json};
use std::{future::Future, time::Duration};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const SEARCH_PAGE_SIZE: usize = 5;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

struct ActivePeer {
    peer: Peer<RoleClient>,
    guard: ResponseGuard,
}

pub enum RequestError {
    Cancelled,
    Failed(String),
}

impl ActivePeer {
    async fn request<T>(
        &self,
        operation: impl Future<Output = Result<T, ServiceError>>,
        cancel: &CancellationToken,
    ) -> Result<T, RequestError> {
        tokio::select! {
            biased;
            () = cancel.cancelled() => Err(RequestError::Cancelled),
            () = self.guard.stop.cancelled() => Err(RequestError::Failed(self.guard.reason().unwrap_or("MCP 连接已停止。").to_owned())),
            result = tokio::time::timeout(REQUEST_TIMEOUT, operation) => match result {
                Ok(Ok(value)) => Ok(value),
                Ok(Err(error)) => {
                    let reason = self.guard.reason().map(str::to_owned)
                        .unwrap_or_else(|| format!("MCP 请求失败：{}", request_error(&error)));
                    Err(RequestError::Failed(reason))
                }
                Err(_) => Err(RequestError::Failed("MCP 请求超时。".to_owned())),
            },
        }
    }
}

impl McpServers {
    fn with_tools<R>(
        &self,
        target: &McpToolTarget,
        execute: impl FnOnce(&ServerConfig, &Capabilities, &[Tool]) -> Result<R, RequestError>,
    ) -> Result<R, RequestError> {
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
        let attempt = registry.connections.attempts.get(&target.server_id);
        let catalog = connected(config, attempt).map_err(|_| {
            RequestError::Failed(format!(
                "MCP 服务器 {} 的目标连接已过期，请重新检查连接并查找工具。",
                config.name
            ))
        })?;
        let Discovery::Ready(tools) = &catalog.tools else {
            return Err(RequestError::Failed(format!(
                "服务器 {} 的工具目录当前不可用。",
                config.name
            )));
        };
        if catalog.tool_generation() != Some(target.generation) {
            return Err(RequestError::Failed(format!(
                "服务器 {} 的工具目录已更新，请重新查找工具。",
                config.name
            )));
        }
        execute(config, catalog, tools)
    }

    pub fn search_tools(
        &self,
        target: &McpToolTarget,
        query: &str,
        offset: usize,
    ) -> Result<Value, RequestError> {
        self.with_tools(target, |config, _, tools| {
            let query = query.to_lowercase();
            let mut matches = tools.iter().filter(|tool| {
                let text = format!("{} {}", tool.name, tool.description.as_deref().unwrap_or_default()).to_lowercase();
                query.split_whitespace().all(|word| text.contains(word))
            }).skip(offset);
            let page = matches.by_ref().take(SEARCH_PAGE_SIZE).map(|tool| json!({
                "name": tool.name, "description": tool.description, "input_schema": tool.input_schema.as_ref(),
            })).collect::<Vec<_>>();
            let next_offset = matches.next().map(|_| offset + page.len());
            Ok(json!({"server":config.name,"server_id":config.id,"generation":target.generation,"tools":page,"next_offset":next_offset}))
        })
    }

    pub async fn call_tool(
        &self,
        target: &McpToolTarget,
        name: String,
        arguments: JsonObject,
        cancel: &CancellationToken,
    ) -> Result<(String, CallToolResult), RequestError> {
        let (server, peer) = self.with_tools(target, |config, catalog, tools| {
            if !tools.iter().any(|tool| tool.name == name) {
                return Err(RequestError::Failed(format!(
                    "服务器 {} 已无工具 {}。",
                    config.name, name
                )));
            }
            Ok((
                config.name.clone(),
                ActivePeer {
                    peer: catalog.peer.clone(),
                    guard: catalog.guard.clone(),
                },
            ))
        })?;
        let parameters = CallToolRequestParams::new(name).with_arguments(arguments);
        let result = peer
            .request(peer.peer.call_tool(parameters), cancel)
            .await?;
        Ok((server, result))
    }
}

impl McpServers {
    pub fn list_resources(&self, server: &str) -> Result<Value, RequestError> {
        let registry = self.registry();
        let configs = registry
            .configs
            .as_ref()
            .map_err(|error| RequestError::Failed(error.clone()))?;
        let config = &configs[find_server(configs, server).map_err(RequestError::Failed)?];
        let catalog = connected(config, registry.connections.attempts.get(&config.id))?;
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

    pub async fn read_resource(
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
        let catalog = connected(config, registry.connections.attempts.get(&server_id))?;
        validate(catalog)?;
        Ok((
            config.name.clone(),
            ActivePeer {
                peer: catalog.peer.clone(),
                guard: catalog.guard.clone(),
            },
        ))
    }
}

impl McpServers {
    pub fn list_prompts(&self, server: &str) -> Result<Value, RequestError> {
        let registry = self.registry();
        let configs = registry
            .configs
            .as_ref()
            .map_err(|error| RequestError::Failed(error.clone()))?;
        let config = &configs[find_server(configs, server).map_err(RequestError::Failed)?];
        let catalog = connected(config, registry.connections.attempts.get(&config.id))?;
        let prompts = discovered(&catalog.prompts, "提示词模板")?;
        let prompts: Vec<_> = prompts.iter().map(|prompt| json!({
            "name": prompt.name, "description": prompt.description, "arguments": prompt.arguments,
        })).collect();
        Ok(json!({"server_id": config.id, "server": config.name, "prompts": prompts}))
    }

    pub async fn get_prompt(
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
) -> Result<&'a Capabilities, RequestError> {
    if let Some(attempt) = attempt
        && !attempt.cancel.is_cancelled()
        && let ConnectionState::Connected(catalog) = &attempt.state
        && !catalog.guard.stop.is_cancelled()
        && !catalog.peer.is_transport_closed()
    {
        return Ok(catalog);
    }
    if let Some(Attempt {
        state: ConnectionState::Failed(failure),
        ..
    }) = attempt
    {
        return Err(RequestError::Failed(failure.reason.clone()));
    }
    Err(RequestError::Failed(format!(
        "MCP 服务器 {} 的目标连接当前不可用。",
        config.name
    )))
}
