use super::{Memory, MemoryContent, MemoryEdit, MemoryEntry, MemoryStatus, MemoryWiki, invalid};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io;
use uuid::Uuid;

#[derive(Deserialize)]
pub struct ExplicitChange {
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Inspection {
    topic: Option<String>,
    id: Option<Uuid>,
    #[serde(default)]
    view: View,
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum View {
    #[default]
    Active,
    Confirmation,
    Management,
}

#[derive(Deserialize)]
struct InspectedEntry {
    id: Uuid,
}

#[derive(Deserialize)]
struct Inspected {
    revision: Option<Uuid>,
    view: Option<View>,
    entries: Option<Vec<InspectedEntry>>,
}

impl View {
    fn permits(self, content: &MemoryContent, at: u64) -> bool {
        match self {
            Self::Active => content.is_active(at),
            Self::Confirmation => {
                content.status != MemoryStatus::Disabled && content.applies_at(at)
            }
            Self::Management => true,
        }
    }
}

pub fn inspect(wiki: &MemoryWiki, query: Inspection, at: u64) -> io::Result<Value> {
    let view = query.view;
    if let Some(id) = query.id {
        if query.topic.is_some() {
            return Err(invalid("请按主题或条目标识查询"));
        }
        let (topic, entry) = wiki
            .entry(id)
            .filter(|(_, entry)| view.permits(&entry.content, at))
            .ok_or_else(|| invalid("当前视图没有该记忆条目"))?;
        return Ok(entries(wiki, view, vec![entry_value(topic, id, entry)]));
    }
    if let Some(topic) = query.topic {
        let page = wiki
            .topics
            .get(&topic)
            .ok_or_else(|| invalid("记忆主题不存在"))?;
        let found = page
            .entries
            .iter()
            .filter(|(_, entry)| view.permits(&entry.content, at))
            .map(|(&id, entry)| entry_value(&topic, id, entry))
            .collect();
        return Ok(entries(wiki, view, found));
    }
    if view == View::Confirmation {
        let found = wiki
            .topics
            .iter()
            .flat_map(|(topic, page)| {
                page.entries
                    .iter()
                    .filter(|(_, entry)| {
                        entry.content.status == MemoryStatus::Pending
                            && entry.content.applies_at(at)
                    })
                    .map(|(&id, entry)| entry_value(topic, id, entry))
            })
            .collect();
        return Ok(entries(wiki, view, found));
    }
    Ok(index(wiki, view, at))
}

fn index(wiki: &MemoryWiki, view: View, at: u64) -> Value {
    let topics: Vec<_> = wiki
        .topics
        .iter()
        .filter(|(_, topic)| {
            view == View::Management
                || topic
                    .entries
                    .values()
                    .any(|entry| view.permits(&entry.content, at))
        })
        .map(|(id, topic)| json!({"id": id, "title": topic.title, "summary": topic.summary}))
        .collect();
    inspection_result(wiki, view, "topics", topics)
}

fn entry_value(topic: &str, id: Uuid, entry: &MemoryEntry) -> Value {
    json!({"topic": topic, "id": id, "entry": entry})
}

fn entries(wiki: &MemoryWiki, view: View, entries: Vec<Value>) -> Value {
    inspection_result(wiki, view, "entries", entries)
}

fn inspection_result(wiki: &MemoryWiki, view: View, key: &str, values: Vec<Value>) -> Value {
    let mut result = json!({"view": view, key: values});
    if view == View::Management {
        result["revision"] = json!(wiki.revision);
    }
    result
}

fn stored_inspection(text: &str) -> Inspected {
    serde_json::from_str(text)
        .unwrap_or_else(|error| panic!("Invalid stored memory lookup: {error}"))
}

/// Only management lookups request the revision needed for an explicit edit.
pub fn is_management_inspection(text: &str) -> bool {
    stored_inspection(text).view == Some(View::Management)
}

pub fn refresh_inspection(wiki: &MemoryWiki, text: &str, at: u64, same_turn: bool) -> String {
    let inspected = stored_inspection(text);
    let Some(view) = inspected.view else {
        return json!({"notice": "Earlier memory lookup. Read the current Wiki if needed."})
            .to_string();
    };
    if view == View::Management {
        return if same_turn && inspected.revision == wiki.revision {
            text.to_owned()
        } else {
            json!({"notice": "Management lookup is stale. Read the current Wiki before changing memory."}).to_string()
        };
    }
    let Some(found) = inspected.entries else {
        return index(wiki, view, at).to_string();
    };
    let refreshed = found
        .into_iter()
        .filter_map(|InspectedEntry { id }| {
            let (topic, entry) = wiki.entry(id)?;
            if !view.permits(&entry.content, at) {
                return None;
            }
            if view == View::Confirmation
                && !same_turn
                && entry.content.status == MemoryStatus::Pending
            {
                return Some(json!({"topic": topic, "id": id, "status": entry.content.status}));
            }
            Some(entry_value(topic, id, entry))
        })
        .collect();
    entries(wiki, view, refreshed).to_string()
}

pub fn change_receipt(text: &str) -> String {
    let mut result: Value = serde_json::from_str(text)
        .unwrap_or_else(|error| panic!("Invalid stored memory change result: {error}"));
    result
        .as_object_mut()
        .unwrap_or_else(|| panic!("Stored memory change did not return an object"))
        .remove("entry");
    result.to_string()
}

impl Memory {
    pub fn apply_explicit(&self, change: ExplicitChange) -> io::Result<Value> {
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
        let (topic, _) = wiki
            .entry(id)
            .unwrap_or_else(|| panic!("Published explicit memory {id} is missing"));
        tracing::info!(%id, action, "已发布用户明确要求的记忆变更");
        Ok(json!({"revision": wiki.revision, "action": action, "topic": topic, "id": id}))
    }
}
