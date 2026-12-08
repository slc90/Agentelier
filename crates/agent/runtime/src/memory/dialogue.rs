use super::{Memory, MemoryContent, MemoryEdit, MemoryStatus, MemoryWiki, invalid};
use serde::Deserialize;
use serde_json::{Value, json};
use std::io;
use uuid::Uuid;

#[derive(Deserialize)]
pub(crate) struct ExplicitChange {
    revision: Option<Uuid>,
    #[serde(flatten)]
    intent: Intent,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum Intent {
    Remember {
        topic: String,
        topic_title: Option<String>,
        topic_summary: Option<String>,
        #[serde(flatten)]
        content: Preference,
    },
    Revise {
        id: Uuid,
        #[serde(flatten)]
        content: Preference,
    },
    Withdraw {
        id: Uuid,
    },
}

#[derive(Deserialize)]
struct Preference {
    title: String,
    body: String,
    situation: String,
    starts_at: Option<u64>,
    ends_at: Option<u64>,
}

impl From<Preference> for MemoryContent {
    fn from(preference: Preference) -> Self {
        Self {
            title: preference.title,
            body: preference.body,
            situation: preference.situation,
            starts_at: preference.starts_at,
            ends_at: preference.ends_at,
            status: MemoryStatus::Active,
        }
    }
}

pub(crate) fn inspect(wiki: &MemoryWiki, topic: Option<&str>) -> io::Result<Value> {
    if let Some(id) = topic {
        let page = wiki
            .topics
            .get(id)
            .ok_or_else(|| invalid("记忆主题不存在"))?;
        return Ok(json!({"revision": wiki.revision, "topic": id, "page": page}));
    }
    let topics: Vec<_> = wiki
        .topics
        .iter()
        .map(|(id, topic)| json!({"id": id, "title": topic.title, "summary": topic.summary}))
        .collect();
    Ok(json!({"revision": wiki.revision, "topics": topics}))
}

impl Memory {
    pub(crate) fn apply_explicit(&self, change: ExplicitChange) -> io::Result<Value> {
        let (id, action) = match &change.intent {
            Intent::Remember { .. } => (Uuid::new_v4(), "remember"),
            Intent::Revise { id, .. } => (*id, "revise"),
            Intent::Withdraw { id } => (*id, "withdraw"),
        };
        let wiki = self.update(|wiki| {
            if wiki.revision != change.revision {
                return Err(invalid("记忆版本已经变化，请重新读取并核对目标后再提交"));
            }
            match change.intent {
                Intent::Remember {
                    topic,
                    topic_title,
                    topic_summary,
                    content,
                } => {
                    let mut edits = Vec::new();
                    if !wiki.topics.contains_key(&topic) {
                        edits.push(MemoryEdit::Topic {
                            topic: topic.clone(),
                            title: topic_title.ok_or_else(|| invalid("新主题缺少名称"))?,
                            summary: topic_summary.ok_or_else(|| invalid("新主题缺少简介"))?,
                            links: Vec::new(),
                        });
                    }
                    edits.push(MemoryEdit::Put {
                        topic,
                        id,
                        content: content.into(),
                        confirmed: true,
                    });
                    Ok(edits)
                }
                Intent::Revise { content, .. } => {
                    let (topic, _) = wiki.entry(id).ok_or_else(|| invalid("记忆条目不存在"))?;
                    Ok(vec![MemoryEdit::Put {
                        topic: topic.to_owned(),
                        id,
                        content: content.into(),
                        confirmed: true,
                    }])
                }
                Intent::Withdraw { .. } => Ok(vec![MemoryEdit::Disable { id }]),
            }
        })?;
        let (topic, entry) = wiki
            .entry(id)
            .unwrap_or_else(|| panic!("Published explicit memory {id} is missing"));
        tracing::info!(%id, action, "已发布用户明确要求的记忆变更");
        Ok(
            json!({"revision": wiki.revision, "action": action, "topic": topic, "id": id, "entry": entry}),
        )
    }
}
