use super::{ToolDefinition, ToolResult};
use crate::memory::{Memory, dialogue};
use agentelier_agent_context::MemoryTool;
use agentelier_agent_records::now;
use agentelier_agent_session_store::{TaskExecution, TaskResources};
use serde_json::{Value, json};
use std::{io, sync::Arc};

pub(super) const GUIDANCE: &str = "Use the long-term memory index as lookup clues. When a relevant detail or condition matters, call memory_inspect with the matching entry ID or topic. The user's current instructions take precedence. Continue with the conversation if a lookup fails.

Use the confirmation view only in a relevant situation. Use pending observations to ask or interpret a confirmation question, never as defaults. You may ask at most one brief, concrete memory question in an exchange when the user's intent for future collaboration is unclear. Silence and one-time exceptions leave the memory unchanged.

When the user clearly asks to remember a reusable preference, confirms one, corrects one, or withdraws one, apply it in this turn. Use the management view to verify the target and revision. Ask when the intended entry or scope is genuinely ambiguous. Quoted examples, one-off directions, project requirements and implementation details do not authorize a change. Reuse the existing ID when confirming, narrowing or withdrawing an entry. If the revision changed, read it again and verify the target. Report a change only after memory_change succeeds. If it fails, report that the change did not take effect.";

pub(super) fn is_tool(name: &str) -> bool {
    MemoryTool::from_name(name).is_some()
}

pub(super) fn inspect(memory: &Arc<Memory>) -> ToolDefinition {
    let memory = Arc::clone(memory);
    ToolDefinition {
        declaration: json!({
            "type": "function",
            "name": MemoryTool::Inspect.name(),
            "description": "Read current long-term memory when you need details for the current task or when the user is managing a preference. Use exactly one of topic or id for a targeted read.",
            "parameters": {
                "type": "object",
                "properties": {
                    "topic": {"type": ["string", "null"], "description": "Topic slug from the summary or index."},
                    "id": {"type": ["string", "null"], "description": "Entry UUID from the summary or a lookup."},
                    "view": {
                        "type": "string", "enum": ["active", "confirmation", "management"], "default": "active",
                        "description": "Active reads currently applicable entries. Confirmation looks for relevant pending observations or rechecks a targeted active preference. Management is for explicit memory requests and can locate inactive entries. Without a topic or ID, active and management return the topic index, and confirmation lists applicable pending observations."
                    }
                },
                "additionalProperties": false
            }
        }),
        run: Arc::new(move |invocation, _, _| {
            let memory = Arc::clone(&memory);
            Box::pin(async move {
                let output = serde_json::from_str(&invocation.arguments)
                    .map_err(io::Error::from)
                    .and_then(|query| dialogue::inspect(&memory.snapshot(), query, now()));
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
            "name": MemoryTool::Change.name(),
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
