use super::{
    McpServers, ServerConfig,
    connection::{ConnectionState, Discovery},
};
use agentelier_agent_turns::{McpOperation, McpToolTarget};
use rmcp::model::Tool;
use serde_json::{Value, json};
use std::collections::HashMap;

const INLINE_BYTES: usize = 16 * 1024;
const TOOL_NAME_SUFFIX_LIMIT: usize = 10;

pub(super) struct Declaration {
    name: String,
    operation: McpOperation,
    value: Value,
}

impl McpServers {
    pub fn append_tool_declarations(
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
            let Some(generation) = catalog.tool_generation() else {
                continue;
            };
            if catalog.guard.stop.is_cancelled() || catalog.peer.is_transport_closed() {
                continue;
            }
            let entries = catalog
                .declarations
                .get_or_init(|| declarations_for(config, tools));
            for entry in entries {
                declarations.push(entry.value.clone());
                targets.insert(
                    entry.name.clone(),
                    McpToolTarget {
                        server_id: config.id,
                        generation,
                        operation: entry.operation.clone(),
                    },
                );
            }
        }
        targets
    }
}

fn declarations_for(config: &ServerConfig, tools: &[Tool]) -> Vec<Declaration> {
    let mut bytes = 0;
    let mut entries = Vec::new();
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
            tool.description.as_deref().unwrap_or_default()
        );
        let value = json!({
            "type": "function", "name": name, "description": description,
            "strict": false, "parameters": tool.input_schema.as_ref(),
        });
        bytes += value.to_string().len() + usize::from(index != 0);
        if bytes <= INLINE_BYTES {
            entries.push(Declaration {
                name,
                operation: McpOperation::Direct(tool.name.to_string()),
                value,
            });
        }
    }
    let sent_bytes = if bytes > INLINE_BYTES {
        entries = directory(config);
        entries
            .iter()
            .map(|entry| entry.value.to_string().len())
            .sum::<usize>()
            + entries.len().saturating_sub(1)
    } else {
        bytes
    };
    tracing::debug!(server = %config.id, tools = tools.len(), full_bytes = bytes, sent_bytes, "已准备 MCP 服务器工具声明");
    entries
}

fn directory(config: &ServerConfig) -> Vec<Declaration> {
    let search = format!("mcp_{}_search", config.id.simple());
    let invoke = format!("mcp_{}_invoke", config.id.simple());
    let server = format!("{} ({})", config.name, config.id);
    let lookup = json!({
        "type": "function", "name": search, "strict": false,
        "description": format!("Search only MCP server {server} by tool name or purpose. Use words from a name or description, or an empty query to browse. Follow next_offset for further matches. Returns input schemas and the connection generation for {invoke}."),
        "parameters": {
            "type":"object", "required":["query"], "additionalProperties":false,
            "properties": {"query":{"type":"string"},"offset":{"type":"integer","minimum":0}}
        }
    });
    let call = json!({
        "type": "function", "name": invoke, "strict": false,
        "description": format!("Call a tool on MCP server {server}. Copy generation and name from {search} and supply arguments matching its input schema. Search again if the connection changed."),
        "parameters": {
            "type":"object", "required":["generation","name","arguments"], "additionalProperties":false,
            "properties":{"generation":{"type":"string"},"name":{"type":"string"},"arguments":{"type":"object","additionalProperties":true}}
        }
    });
    vec![
        Declaration {
            name: search,
            operation: McpOperation::Search,
            value: lookup,
        },
        Declaration {
            name: invoke,
            operation: McpOperation::Invoke,
            value: call,
        },
    ]
}
