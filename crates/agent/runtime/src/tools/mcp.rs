use super::{ToolDefinition, ToolResult};
use crate::mcp::{McpServers, TransportConfig};
use agentelier_agent_session_store::{TaskExecution, TaskResources};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::sync::Arc;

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

pub(super) fn definitions(servers: &Arc<McpServers>) -> [ToolDefinition; 3] {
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
        definition(
            servers,
            "mcp_delete",
            "Delete a configured MCP server when the user requests removal and the target is clear. Ask which server if the target is ambiguous.",
            target,
            |servers, args: Target| servers.delete(&args.server),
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

fn output(value: Result<Value, String>) -> (TaskExecution, Value) {
    match value {
        Ok(value) => (TaskExecution::Succeeded, value),
        Err(error) => (TaskExecution::Failed, json!({"error": error})),
    }
}
