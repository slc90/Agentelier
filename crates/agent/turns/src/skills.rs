use agentelier_agent_context::CHAT_DEVELOPER_MESSAGE;
use agentelier_agent_session_store::UserMessage;
use serde_json::json;
use std::{borrow::Cow, path::PathBuf};

const EXPLICIT_HEADER: &str = "\n\n以下资料由用户为本轮的各条消息显式选用，按消息接纳顺序列出。按对应消息使用 Skill 说明及说明所在位置，沿用本任务的权限。\n";

#[derive(Debug)]
pub struct SelectedSkill {
    pub name: String,
    pub instructions: String,
    pub source: PathBuf,
}

pub struct QueuedUser {
    pub(crate) user: UserMessage,
    instructions: Option<String>,
}

impl QueuedUser {
    pub fn new(user: UserMessage, skills: Vec<SelectedSkill>) -> Self {
        let instructions = (!skills.is_empty()).then(|| {
            tracing::debug!(message_id = %user.id, skills = ?skills.iter().map(|skill| &skill.name).collect::<Vec<_>>(),
                "已读取消息显式选择的 Skill");
            let skills: Vec<_> = skills
                .into_iter()
                .map(|skill| json!({
                    "name": skill.name, "source": skill.source, "instructions": skill.instructions
                }))
                .collect();
            json!({"message_id": user.id, "skills": skills}).to_string()
        });
        Self { user, instructions }
    }
}

#[derive(Default)]
pub(crate) struct TaskSkills(String);

impl TaskSkills {
    pub(crate) fn append(&mut self, queued: QueuedUser) -> UserMessage {
        if let Some(instructions) = queued.instructions {
            if self.0.is_empty() {
                self.0.push_str(EXPLICIT_HEADER);
            }
            self.0.push_str(&instructions);
            self.0.push('\n');
        }
        queued.user
    }

    pub(crate) fn active_bytes(&self) -> usize {
        self.0.len()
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
        if queued != 0 && self.0.is_empty() {
            queued + EXPLICIT_HEADER.len()
        } else {
            queued
        }
    }

    pub(crate) fn developer_message(&self) -> Cow<'_, str> {
        if self.0.is_empty() {
            Cow::Borrowed(CHAT_DEVELOPER_MESSAGE)
        } else {
            Cow::Owned(format!("{CHAT_DEVELOPER_MESSAGE}{}", self.0))
        }
    }
}
