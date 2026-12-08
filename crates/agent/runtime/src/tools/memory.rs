use super::{ToolDefinition, ToolResult};
use crate::memory::{Memory, dialogue};
use agentelier_agent_session_store::{TaskExecution, TaskResources};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{io, sync::Arc};

pub(super) const GUIDANCE: &str = "When the user clearly asks to remember a reusable collaboration preference, confirms one, corrects one, or asks to withdraw one, apply it in this turn. Understand references from the conversation. Ask a focused question if the intended entry or scope is genuinely ambiguous. Quoted examples, one-off directions, project requirements and implementation details do not authorize a memory change. Read the global memory index and relevant topic before writing. Reuse an existing entry ID for the same preference, including pending observations and explicit re-confirmations. Call memory_change before reporting a change. Confirm only after the tool returns success. If the tool fails, report that the change did not take effect.";

pub(super) fn is_tool(name: &str) -> bool {
    matches!(name, "memory_inspect" | "memory_change")
}

pub(super) fn inspect(memory: &Arc<Memory>) -> ToolDefinition {
    #[derive(Deserialize)]
    struct Arguments {
        topic: Option<String>,
    }

    let memory = Arc::clone(memory);
    ToolDefinition {
        declaration: json!({
            "type": "function",
            "name": "memory_inspect",
            "description": "Look up the current global memory revision and topics when interpreting an explicit memory request. Omit topic for the index. Pass an index topic ID to read its entries, including pending and withdrawn entries, so you can identify the intended item.",
            "parameters": {
                "type": "object",
                "properties": {"topic": {"type": ["string", "null"]}},
                "additionalProperties": false
            }
        }),
        run: Arc::new(move |invocation, _, _| {
            let memory = Arc::clone(&memory);
            Box::pin(async move {
                let output = serde_json::from_str::<Arguments>(&invocation.arguments)
                    .map_err(io::Error::from)
                    .and_then(|params| {
                        dialogue::inspect(&memory.snapshot(), params.topic.as_deref())
                    });
                result(output)
            })
        }),
    }
}

pub(super) fn change(memory: &Arc<Memory>) -> ToolDefinition {
    let memory = Arc::clone(memory);
    ToolDefinition {
        declaration: json!({
            "type": "function",
            "name": "memory_change",
            "description": "Commit one clearly authorized global memory change. Use remember for a new preference, revise to confirm or correct an existing entry, and withdraw to disable an entry. Use the revision from memory_inspect and preserve the user's stated conditions.",
            "parameters": {
                "type": "object",
                "required": ["revision", "action"],
                "additionalProperties": false,
                "properties": {
                    "revision": {"type": ["string", "null"], "description": "Current revision from memory_inspect. Null for an empty wiki."},
                    "action": {"type": "string", "enum": ["remember", "revise", "withdraw"]},
                    "id": {"type": "string", "description": "Required for revise or withdraw. Use the existing entry ID."},
                    "topic": {"type": "string", "description": "Required for remember. Use an existing topic ID or a concise lowercase ASCII slug."},
                    "topic_title": {"type": "string", "description": "Name when creating a new topic."},
                    "topic_summary": {"type": "string", "description": "One sentence describing a new topic."},
                    "title": {"type": "string", "description": "Required for remember and revise."},
                    "body": {"type": "string", "description": "Reusable collaboration preference, required for remember and revise."},
                    "situation": {"type": "string", "description": "When the preference applies, required for remember and revise."},
                    "starts_at": {"type": ["integer", "null"], "description": "Optional inclusive start in Unix milliseconds."},
                    "ends_at": {"type": ["integer", "null"], "description": "Optional exclusive end in Unix milliseconds."}
                }
            }
        }),
        run: Arc::new(move |invocation, cancel, _| {
            let memory = Arc::clone(&memory);
            Box::pin(async move {
                let output = tokio::task::spawn_blocking(move || {
                    if cancel.is_cancelled() {
                        return Err(io::Error::new(io::ErrorKind::Interrupted, "记忆变更已取消"));
                    }
                    let change = serde_json::from_str(&invocation.arguments)?;
                    memory.apply_explicit(change)
                })
                .await
                .unwrap_or_else(|error| {
                    panic!("Explicit memory operation did not complete: {error}")
                });
                result(output)
            })
        }),
    }
}

fn result(output: io::Result<Value>) -> ToolResult {
    let (execution, value) = match output {
        Ok(value) => (TaskExecution::Succeeded, value),
        Err(error) => (TaskExecution::Failed, json!({"error": error.to_string()})),
    };
    ToolResult {
        execution,
        text: value.to_string(),
        resources: TaskResources::None,
        attachments: Vec::new(),
    }
}
