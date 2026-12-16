use agentelier_agent_session_store::UserMessage;
use serde_json::json;
use std::{path::PathBuf, time::Instant};
use uuid::Uuid;

const EXPLICIT_HEADER: &str = "\n\n以下是用户为本轮各条消息显式选用的 Skill 和 MCP 服务器，按消息接纳顺序列出。按对应消息使用 Skill 说明及说明所在位置。按 MCP 服务器标识选择该服务器的可用能力。服务器启用需要用户明确提出。沿用本任务的权限。\n";
const MATCHING_HEADER: &str = "\n\n按任务用途判断是否使用以下 Skill。选中后，通过当前任务已有工具读取其说明文件和需要的配套资源。已有显式说明时直接使用该说明。\n";

#[derive(Debug)]
pub struct SelectedSkill {
    pub name: String,
    pub instructions: String,
    pub source: Option<PathBuf>,
}

pub struct SkillSuggestion {
    pub name: String,
    pub description: String,
    pub instructions_path: PathBuf,
}

pub struct SelectedMcpServer {
    pub id: Uuid,
    pub name: String,
}

pub struct QueuedUser {
    pub(crate) user: UserMessage,
    pub(crate) submitted_at: Instant,
    instructions: Option<String>,
}

impl QueuedUser {
    pub fn with_tool_instructions(user: UserMessage, instructions: String) -> Self {
        Self {
            user,
            submitted_at: Instant::now(),
            instructions: Some(instructions),
        }
    }

    pub fn new(
        user: UserMessage,
        skills: Vec<SelectedSkill>,
        mcp_servers: Vec<SelectedMcpServer>,
    ) -> Self {
        let instructions = (!skills.is_empty() || !mcp_servers.is_empty()).then(|| {
            tracing::debug!(
                message_id = %user.id,
                skills = ?skills.iter().map(|skill| &skill.name).collect::<Vec<_>>(),
                mcp_servers = ?mcp_servers.iter().map(|server| (&server.name, server.id)).collect::<Vec<_>>(),
                "已解析消息中的 Skill 与 MCP 引用"
            );
            let skills: Vec<_> = skills
                .into_iter()
                .map(|skill| json!({
                    "name": skill.name, "source": skill.source, "instructions": skill.instructions
                }))
                .collect();
            let mcp_servers: Vec<_> = mcp_servers.into_iter()
                .map(|server| json!({"id": server.id, "name": server.name}))
                .collect();
            json!({"message_id": user.id, "skills": skills, "mcp_servers": mcp_servers}).to_string()
        });
        Self {
            user,
            submitted_at: Instant::now(),
            instructions,
        }
    }
}

pub(crate) struct TaskInstructions {
    blocks: Vec<String>,
    has_explicit: bool,
}

impl TaskInstructions {
    pub(crate) fn new(mut suggestions: Vec<SkillSuggestion>) -> Self {
        let mut blocks = Vec::new();
        if !suggestions.is_empty() {
            suggestions.sort_by(|left, right| left.name.cmp(&right.name));
            let metadata: Vec<_> = suggestions
                .into_iter()
                .map(|skill| {
                    json!({
                        "name": skill.name, "description": skill.description,
                        "instructions_path": skill.instructions_path,
                    })
                })
                .collect();
            blocks.push(format!("{MATCHING_HEADER}{}", json!(metadata)));
        }
        Self {
            blocks,
            has_explicit: false,
        }
    }

    pub(crate) fn add_persistent(&mut self, settings: agentelier_agent_models::PersistentSettings) {
        if let Some(template) = settings
            .instructions
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let text = template
                .replace("{{ approval_request_channel }}", "")
                .replace("{{ async_message_tool }}", "request_user_input");
            self.blocks
                .push(format!("\n<persistent_mode>\n{text}\n</persistent_mode>\n"));
        }
    }

    pub(crate) fn append(&mut self, queued: QueuedUser) -> UserMessage {
        if let Some(instructions) = queued.instructions {
            let header = if self.has_explicit {
                ""
            } else {
                EXPLICIT_HEADER
            };
            self.blocks.push(format!("{header}{instructions}\n"));
            self.has_explicit = true;
        }
        queued.user
    }

    pub(crate) fn active_bytes(&self) -> usize {
        self.blocks.iter().map(String::len).sum()
    }

    pub(crate) fn queued_bytes<'a>(
        &self,
        queue: impl IntoIterator<Item = &'a QueuedUser>,
    ) -> usize {
        let queued = queue
            .into_iter()
            .filter_map(|entry| entry.instructions.as_ref())
            .map(|instructions| instructions.len() + '\n'.len_utf8())
            .sum::<usize>();
        if queued != 0 && !self.has_explicit {
            queued + EXPLICIT_HEADER.len()
        } else {
            queued
        }
    }

    pub(crate) fn blocks(&self) -> &[String] {
        &self.blocks
    }
}
