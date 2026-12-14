use super::{ToolDefinition, ToolFuture, ToolResult};
use agentelier_agent_mcp::{McpServers, RequestError, TransportConfig};
use agentelier_agent_session_store::{TaskExecution, TaskResources};
use agentelier_agent_turns::{McpOperation, ToolInvocation};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Arc};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Add {
    name: String,
    transport: TransportConfig,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Target {
    server: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadResource {
    server_id: Uuid,
    uri: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GetPrompt {
    server_id: Uuid,
    name: String,
    arguments: BTreeMap<String, String>,
}

pub(super) fn definitions(servers: &Arc<McpServers>) -> [ToolDefinition; 9] {
    let target = json!({
        "type": "object", "additionalProperties": false, "required": ["server"],
        "properties": {"server": {"type": "string", "description": "Exact configured server name or stable ID."}}
    });
    [
        definition(
            servers,
            "mcp_list",
            "List the app's configured MCP servers and their running state. Use the list to identify the intended server. If the user has not identified one target, ask them which server they mean.",
            json!({"type": "object", "additionalProperties": false, "properties": {}}),
            |servers, _: NoArguments| servers.list(),
        ),
        definition(
            servers,
            "mcp_add",
            "Register an MCP server when requested using the user's name and connection details. Ask for missing details before adding a server. Registration leaves the server disabled.",
            json!({
                "type": "object", "additionalProperties": false, "required": ["name", "transport"],
                "properties": {
                    "name": {"type": "string", "description": "Unique name containing letters, numbers, hyphens or underscores."},
                    "transport": {"anyOf": [
                        {"type": "object", "additionalProperties": false, "required": ["type", "command", "args"],
                         "properties": {"type": {"type": "string", "enum": ["stdio"]},
                            "command": {"type": "string", "description": "Executable path or executable on PATH."},
                            "args": {"type": "array", "items": {"type": "string"}, "description": "Separate launch arguments, or an empty array."}}},
                        {"type": "object", "additionalProperties": false, "required": ["type", "endpoint"],
                         "properties": {"type": {"type": "string", "enum": ["streamable_http"]},
                            "endpoint": {"type": "string", "description": "Streamable HTTP endpoint URL."}}}
                    ]}
                }
            }),
            |servers, args: Add| servers.add(args.name, args.transport),
        ),
        target_definition(
            servers,
            "mcp_delete",
            "Delete a configured MCP server when the user requests removal and the target is clear. Ask which server if the target is ambiguous.",
            target.clone(),
            TargetOperation::Delete,
        ),
        target_definition(
            servers,
            "mcp_enable",
            "Connect a configured MCP server after the user explicitly asks to enable or connect that server. When a task refers to a disabled server, report its status and wait for explicit authorization to connect. Use mcp_list to identify clear targets and ask which server if ambiguous. This operation waits for tool discovery.",
            target.clone(),
            TargetOperation::Enable,
        ),
        target_definition(
            servers,
            "mcp_disable",
            "Disconnect a configured MCP server when the user requests disabling it, keeping its configuration. Ask which server if the target is ambiguous.",
            target.clone(),
            TargetOperation::Disable,
        ),
        request_definition(
            servers,
            "mcp_list_resources",
            "List the discovered MCP resources on a configured server. The list gives URI and description, and its stable server ID is required for reading.",
            target.clone(),
            async |servers, args: Target, _| servers.list_resources(&args.server),
        ),
        request_definition(
            servers,
            "mcp_read_resource",
            "Read the content of a discovered MCP resource when needed for the current task. Use mcp_list_resources to identify the server ID and exact URI.",
            json!({
                "type": "object", "additionalProperties": false, "required": ["server_id", "uri"],
                "properties": {"server_id": {"type": "string"}, "uri": {"type": "string"}}
            }),
            async |servers, args: ReadResource, cancel| {
                servers
                    .read_resource(args.server_id, args.uri, &cancel)
                    .await
            },
        ),
        request_definition(
            servers,
            "mcp_list_prompts",
            "List the discovered prompt templates on a configured MCP server, with their descriptions and argument requirements.",
            target.clone(),
            async |servers, args: Target, _| servers.list_prompts(&args.server),
        ),
        request_definition(
            servers,
            "mcp_get_prompt",
            "Fetch a discovered MCP prompt template with the values for this task. Use mcp_list_prompts to identify the server ID, template name and required arguments.",
            json!({
                "type": "object", "additionalProperties": false,
                "required": ["server_id", "name", "arguments"],
                "properties": {
                    "server_id": {"type": "string"},
                    "name": {"type": "string"},
                    "arguments": {"type": "object", "additionalProperties": {"type": "string"}}
                }
            }),
            async |servers, args: GetPrompt, cancel| {
                let arguments = args
                    .arguments
                    .into_iter()
                    .map(|(key, value)| (key, Value::String(value)))
                    .collect();
                servers
                    .get_prompt(args.server_id, args.name, arguments, &cancel)
                    .await
            },
        ),
    ]
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoArguments {}

fn definition<T: DeserializeOwned + Send + 'static>(
    servers: &Arc<McpServers>,
    name: &str,
    description: &str,
    parameters: Value,
    execute: fn(&McpServers, T) -> Result<Value, String>,
) -> ToolDefinition {
    let servers = Arc::clone(servers);
    ToolDefinition {
        declaration: json!({"type": "function", "name": name, "description": description, "parameters": parameters, "strict": false}),
        run: Arc::new(move |invocation, cancel, _| {
            let servers = Arc::clone(&servers);
            Box::pin(async move {
                let args = serde_json::from_str(&invocation.arguments);
                let value = match args {
                    Ok(args) => tokio::task::spawn_blocking(move || {
                        if cancel.is_cancelled() {
                            return (
                                TaskExecution::Cancelled,
                                json!({"error": "MCP 操作已取消。"}),
                            );
                        }
                        output(execute(&servers, args))
                    })
                    .await
                    .unwrap_or_else(|error| {
                        panic!("MCP configuration operation failed to run: {error}")
                    }),
                    Err(error) => output(Err(format!("MCP 工具参数无效：{error}"))),
                };
                ToolResult {
                    execution: value.0,
                    text: value.1.to_string(),
                    resources: TaskResources::None,
                    attachments: Vec::new(),
                }
            })
        }),
    }
}

#[derive(Clone, Copy)]
enum TargetOperation {
    Enable,
    Disable,
    Delete,
}

fn target_definition(
    servers: &Arc<McpServers>,
    name: &str,
    description: &str,
    parameters: Value,
    operation: TargetOperation,
) -> ToolDefinition {
    let servers = Arc::clone(servers);
    ToolDefinition {
        declaration: json!({"type": "function", "name": name, "description": description, "parameters": parameters, "strict": true}),
        run: Arc::new(move |invocation, cancel, _| {
            let servers = Arc::clone(&servers);
            Box::pin(async move {
                let value = match serde_json::from_str::<Target>(&invocation.arguments) {
                    Ok(args) => {
                        let value = match operation {
                            TargetOperation::Enable => servers.enable(&args.server, &cancel).await,
                            TargetOperation::Disable => servers.disable(&args.server).await,
                            TargetOperation::Delete => servers.delete(args.server).await,
                        };
                        if matches!(operation, TargetOperation::Enable) && cancel.is_cancelled() {
                            (
                                TaskExecution::Cancelled,
                                json!({"error":"已停止等待 MCP 服务器启用结果。"}),
                            )
                        } else {
                            output(value)
                        }
                    }
                    Err(error) => output(Err(format!("MCP 工具参数无效：{error}"))),
                };
                ToolResult {
                    execution: value.0,
                    text: value.1.to_string(),
                    resources: TaskResources::None,
                    attachments: Vec::new(),
                }
            })
        }),
    }
}

fn request_definition<T: DeserializeOwned + 'static>(
    servers: &Arc<McpServers>,
    name: &str,
    description: &str,
    parameters: Value,
    execute: impl AsyncFn(Arc<McpServers>, T, CancellationToken) -> Result<Value, RequestError>
    + Copy
    + Send
    + Sync
    + 'static,
) -> ToolDefinition {
    let servers = Arc::clone(servers);
    ToolDefinition {
        declaration: json!({"type": "function", "name": name, "description": description, "parameters": parameters, "strict": false}),
        run: Arc::new(move |invocation, cancel, _| {
            let servers = Arc::clone(&servers);
            Box::pin(async move {
                match serde_json::from_str::<T>(&invocation.arguments) {
                    Ok(args) => match execute(servers, args, cancel).await {
                        Ok(value) => tool_result((TaskExecution::Succeeded, value)),
                        Err(error) => request_error(error),
                    },
                    Err(error) => failed(format!("MCP 工具参数无效：{error}")),
                }
            })
        }),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Search {
    query: String,
    #[serde(default)]
    offset: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Invoke {
    generation: Uuid,
    name: String,
    arguments: serde_json::Map<String, Value>,
}

pub(super) fn call_tool(
    servers: Arc<McpServers>,
    invocation: ToolInvocation,
    cancel: CancellationToken,
) -> ToolFuture {
    let target = invocation
        .mcp_target
        .unwrap_or_else(|| panic!("MCP invocation lost its bound target"));
    Box::pin(async move {
        let raw = &invocation.arguments;
        let (tool, arguments) = match &target.operation {
            McpOperation::Search => {
                let args = match serde_json::from_str::<Search>(raw) {
                    Ok(args) => args,
                    Err(error) => return failed(format!("MCP 工具搜索参数无效：{error}")),
                };
                return match servers.search_tools(&target, &args.query, args.offset) {
                    Ok(matches) => tool_result((TaskExecution::Succeeded, matches)),
                    Err(error) => request_error(error),
                };
            }
            McpOperation::Invoke => {
                let args = match serde_json::from_str::<Invoke>(raw) {
                    Ok(args) => args,
                    Err(error) => return failed(format!("MCP 工具调用参数无效：{error}")),
                };
                if args.generation != target.generation {
                    return failed("MCP 工具搜索结果已过期，请在当前连接重新查找工具。".to_owned());
                }
                (args.name, args.arguments)
            }
            McpOperation::Direct(name) => match serde_json::from_str(raw) {
                Ok(arguments) => (name.clone(), arguments),
                Err(error) => return failed(format!("MCP 工具参数无效：{error}")),
            },
        };
        let server_id = target.server_id;
        match servers
            .call_tool(&target, tool.clone(), arguments, &cancel)
            .await
        {
            Ok((server, result)) => {
                let execution = if result.is_error == Some(true) {
                    TaskExecution::Failed
                } else {
                    TaskExecution::Succeeded
                };
                tool_result((
                    execution,
                    json!({"server_id": server_id, "server": server, "tool": tool, "result": result}),
                ))
            }
            Err(error) => request_error(error),
        }
    })
}

fn request_error(error: RequestError) -> ToolResult {
    match error {
        RequestError::Cancelled => tool_result((
            TaskExecution::Cancelled,
            json!({"error": "MCP 操作已取消。"}),
        )),
        RequestError::Failed(reason) => failed(reason),
    }
}

fn failed(reason: String) -> ToolResult {
    tool_result(output(Err(reason)))
}

fn tool_result((execution, value): (TaskExecution, Value)) -> ToolResult {
    ToolResult {
        execution,
        text: value.to_string(),
        resources: TaskResources::None,
        attachments: Vec::new(),
    }
}

fn output(value: Result<Value, String>) -> (TaskExecution, Value) {
    match value {
        Ok(value) => (TaskExecution::Succeeded, value),
        Err(error) => (TaskExecution::Failed, json!({"error": error})),
    }
}
