use agentelier_agent_context::CHAT_DEVELOPER_MESSAGE;
use agentelier_agent_session_store::UserMessage;
use serde_json::json;
use std::{borrow::Cow, path::PathBuf};

const EXPLICIT_HEADER: &str = "\n\n以下资料由用户为本轮的各条消息显式选用，按消息接纳顺序列出。按对应消息使用 Skill 说明及说明所在位置，沿用本任务的权限。\n";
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

pub(crate) struct TaskSkills {
    matching: String,
    explicit: String,
}

impl TaskSkills {
    pub(crate) fn new(suggestions: Vec<SkillSuggestion>) -> Self {
        let matching = if suggestions.is_empty() {
            String::new()
        } else {
            let metadata: Vec<_> = suggestions
                .into_iter()
                .map(|skill| {
                    json!({
                        "name": skill.name, "description": skill.description,
                        "instructions_path": skill.instructions_path,
                    })
                })
                .collect();
            format!("{MATCHING_HEADER}{}", json!(metadata))
        };
        Self {
            matching,
            explicit: String::new(),
        }
    }

    pub(crate) fn append(&mut self, queued: QueuedUser) -> UserMessage {
        if let Some(instructions) = queued.instructions {
            if self.explicit.is_empty() {
                self.explicit.push_str(EXPLICIT_HEADER);
            }
            self.explicit.push_str(&instructions);
            self.explicit.push('\n');
        }
        queued.user
    }

    pub(crate) fn active_bytes(&self) -> usize {
        self.matching.len() + self.explicit.len()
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
        if queued != 0 && self.explicit.is_empty() {
            queued + EXPLICIT_HEADER.len()
        } else {
            queued
        }
    }

    pub(crate) fn developer_message(&self) -> Cow<'_, str> {
        if self.active_bytes() == 0 {
            Cow::Borrowed(CHAT_DEVELOPER_MESSAGE)
        } else {
            Cow::Owned(format!(
                "{CHAT_DEVELOPER_MESSAGE}{}{}",
                self.matching, self.explicit
            ))
        }
    }
}
