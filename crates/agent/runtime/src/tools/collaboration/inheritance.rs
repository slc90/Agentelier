use super::NAMESPACE;
use crate::tools::memory;
use agentelier_agent_context::EffectiveContext;
use agentelier_agent_turns::{McpToolTarget, ToolDeclarations, ToolDestination};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

pub(super) struct ChildPermissions {
    functions: HashSet<String>,
    clock: HashSet<String>,
    web_search: bool,
    mcp: HashMap<String, McpToolTarget>,
}

impl ChildPermissions {
    pub(super) fn restrict(&self, tools: &mut ToolDeclarations) {
        tools.items.retain_mut(|tool| {
            if tool["name"] == agentelier_agent_context::SPEAK_TOOL
                || tool["name"] == crate::tools::companion::NAME
                || tool["name"] == agentelier_agent_session_store::QUESTION_TOOL
            {
                return false;
            }
            let name = tool["name"].as_str().unwrap_or_default();
            match tool["type"].as_str() {
                Some("web_search") => self.web_search,
                Some("namespace") if name == "clock" => {
                    let clock = tool["tools"]
                        .as_array_mut()
                        .unwrap_or_else(|| panic!("Clock namespace has no members"));
                    clock.retain(|member| {
                        member["name"]
                            .as_str()
                            .is_some_and(|name| self.clock.contains(name))
                    });
                    !clock.is_empty()
                }
                Some("function") => match tools.mcp_targets.get(name) {
                    Some(target) => self.mcp.get(name) == Some(target),
                    None => self.functions.contains(name),
                },
                _ => false,
            }
        });
        tools
            .mcp_targets
            .retain(|name, target| self.mcp.get(name) == Some(target));
    }
}

pub(super) fn child_tools(destination: &ToolDestination) -> Arc<ChildPermissions> {
    let parent = destination.request_tools();
    let mut functions: HashSet<_> = parent
        .deferred
        .iter()
        .filter(|name| !memory::is_tool(name) && name.as_str() != NAMESPACE)
        .cloned()
        .collect();
    let mut clock = HashSet::new();
    let mut web_search = false;
    for tool in &parent.items {
        match tool["type"].as_str() {
            Some("web_search") => web_search = true,
            Some("namespace") if tool["name"] == "clock" => {
                for item in tool["tools"]
                    .as_array()
                    .unwrap_or_else(|| panic!("Clock namespace has no members"))
                {
                    if let Some(name) = item["name"].as_str() {
                        clock.insert(name.to_owned());
                    }
                }
            }
            Some("function") => {
                if let Some(name) = tool["name"].as_str()
                    && !memory::is_tool(name)
                    && !parent.mcp_targets.contains_key(name)
                {
                    functions.insert(name.to_owned());
                }
            }
            _ => {}
        }
    }
    Arc::new(ChildPermissions {
        functions,
        clock,
        web_search,
        mcp: parent.mcp_targets.clone(),
    })
}

pub(super) fn replayable_history(history: Option<&[Value]>) -> Result<Vec<Value>, String> {
    let history = history.ok_or("这次委派请求没有可重放的历史快照。")?;
    let mut pending = HashSet::new();
    for item in history {
        match item["type"].as_str() {
            Some("function_call")
                if item["call_id"]
                    .as_str()
                    .is_some_and(|id| pending.insert(id)) => {}
            Some("function_call_output")
                if item["call_id"]
                    .as_str()
                    .is_some_and(|id| pending.remove(id)) => {}
            Some("function_call" | "function_call_output" | "item_reference") | None => {
                return Err("委派请求包含无法重放的工具调用或历史引用。".to_owned());
            }
            Some(_) => {}
        }
    }
    if !pending.is_empty() {
        return Err("委派请求历史仍有未交付结果的工具调用。".to_owned());
    }
    Ok(history
        .iter()
        .filter(|item| !EffectiveContext::is_stop_marker(item))
        .cloned()
        .collect())
}
