pub(crate) mod consolidation;
pub mod dialogue;
pub(crate) mod jobs;
mod markdown;
pub(crate) mod observation;
mod scan;
pub(crate) mod schedule;
mod summary;

use agentelier_agent_models::{GPT_6_3_ASTRA, ModelSelection};
use agentelier_agent_records::now;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};
use uuid::Uuid;

fn background_model() -> ModelSelection {
    ModelSelection {
        model: GPT_6_3_ASTRA.to_owned(),
        effort: "low".to_owned(),
        fast: false,
        subagent: None,
    }
}

pub struct Memory {
    root: PathBuf,
    published: Mutex<Publication>,
    on_publish: Box<dyn Fn() + Send + Sync>,
}

struct Publication {
    wiki: Arc<MemoryWiki>,
    scan: scan::ScanProgress,
    summary: summary::PublishedSummary,
}

pub use scan::MemoryScanRange;

#[derive(Clone, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct MemoryWiki {
    #[schemars(with = "Option<String>")]
    pub revision: Option<Uuid>,
    pub topics: BTreeMap<String, MemoryTopic>,
}

#[derive(Clone, Deserialize, PartialEq, Eq, Serialize, JsonSchema)]
pub struct MemoryTopic {
    pub title: String,
    pub summary: String,
    #[serde(default)]
    pub links: Vec<String>,
    #[schemars(with = "BTreeMap<String, MemoryEntry>")]
    pub entries: BTreeMap<Uuid, MemoryEntry>,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemoryStatus {
    Pending,
    Active,
    Disabled,
}

#[derive(Clone, Deserialize, PartialEq, Eq, Serialize, JsonSchema)]
pub struct MemoryContent {
    pub title: String,
    pub body: String,
    pub situation: String,
    pub status: MemoryStatus,
    pub starts_at: Option<u64>,
    pub ends_at: Option<u64>,
}

#[derive(Clone, Deserialize, PartialEq, Eq, Serialize, JsonSchema)]
pub struct MemoryEntry {
    #[serde(flatten)]
    pub content: MemoryContent,
    pub added_at: u64,
    pub revised_at: u64,
    pub confirmed_at: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum MemoryEdit {
    Topic {
        topic: String,
        title: String,
        summary: String,
        #[serde(default)]
        links: Vec<String>,
    },
    RemoveTopic {
        topic: String,
    },
    Put {
        topic: String,
        #[schemars(with = "String")]
        id: Uuid,
        content: MemoryContent,
        #[serde(default)]
        confirmed: bool,
    },
    Disable {
        #[schemars(with = "String")]
        id: Uuid,
    },
}

impl Memory {
    pub fn open(
        lumi_space: &Path,
        on_publish: impl Fn() + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let root = lumi_space.join("memory");
        let (wiki, scan) = markdown::read(&root)?;
        let summary = summary::PublishedSummary::build(&wiki, now());
        Ok(Self {
            root,
            on_publish: Box::new(on_publish),
            published: Mutex::new(Publication {
                wiki: Arc::new(wiki),
                scan: scan.unwrap_or_default(),
                summary,
            }),
        })
    }

    fn published(&self) -> MutexGuard<'_, Publication> {
        self.published
            .lock()
            .unwrap_or_else(|_| panic!("Published memory lock was poisoned"))
    }

    pub fn snapshot(&self) -> Arc<MemoryWiki> {
        Arc::clone(&self.published().wiki)
    }

    pub fn publish(&self, edits: Vec<MemoryEdit>) -> io::Result<Arc<MemoryWiki>> {
        self.update(|_| Ok(edits))
    }

    fn update(
        &self,
        edits: impl FnOnce(&MemoryWiki) -> io::Result<Vec<MemoryEdit>>,
    ) -> io::Result<Arc<MemoryWiki>> {
        let mut published = self.published();
        let edits = edits(&published.wiki)?;
        let scan = published.scan.clone();
        self.commit(&mut published, edits, scan)
    }

    fn commit(
        &self,
        published: &mut Publication,
        edits: Vec<MemoryEdit>,
        scan: scan::ScanProgress,
    ) -> io::Result<Arc<MemoryWiki>> {
        let mut wiki = (*published.wiki).clone();
        let has_edits = !edits.is_empty();
        let at = now();
        for edit in edits {
            wiki.apply(edit, at)?;
        }
        let topics_changed = has_edits && wiki.topics != published.wiki.topics;
        if topics_changed {
            wiki.validate()?;
        }
        wiki.revision = Some(Uuid::new_v4());
        markdown::publish(&self.root, &wiki, published.wiki.revision, &scan)?;
        let published_at = now();
        if topics_changed || !published.summary.covers(published_at) {
            published.summary.replace(&wiki, published_at);
        }
        published.wiki = Arc::new(wiki);
        published.scan = scan;
        (self.on_publish)();
        Ok(Arc::clone(&published.wiki))
    }
}

impl MemoryWiki {
    fn entry(&self, id: Uuid) -> Option<(&str, &MemoryEntry)> {
        self.topics
            .iter()
            .find_map(|(topic, page)| page.entries.get(&id).map(|entry| (topic.as_str(), entry)))
    }

    pub fn active(&self, at: u64) -> Self {
        let mut view = self.clone();
        view.topics.retain(|_, topic| {
            topic.entries.retain(|_, entry| entry.content.is_active(at));
            !topic.entries.is_empty()
        });
        let topic_ids: std::collections::BTreeSet<_> = view.topics.keys().cloned().collect();
        for topic in view.topics.values_mut() {
            topic.links.retain(|link| topic_ids.contains(link));
        }
        view
    }

    fn apply(&mut self, edit: MemoryEdit, at: u64) -> io::Result<()> {
        match edit {
            MemoryEdit::Topic {
                topic,
                title,
                summary,
                links,
            } => {
                let previous = self.topics.remove(&topic);
                self.topics.insert(
                    topic,
                    MemoryTopic {
                        title,
                        summary,
                        links,
                        entries: previous.map(|page| page.entries).unwrap_or_default(),
                    },
                );
            }
            MemoryEdit::RemoveTopic { topic } => {
                let page = self
                    .topics
                    .get(&topic)
                    .ok_or_else(|| invalid("主题不存在"))?;
                if !page.entries.is_empty() {
                    return Err(invalid("移除主题前须移动其条目"));
                }
                self.topics.remove(&topic);
            }
            MemoryEdit::Put {
                topic,
                id,
                content,
                confirmed,
            } => {
                if !self.topics.contains_key(&topic) {
                    return Err(invalid("条目所属主题不存在"));
                }
                let previous = self
                    .topics
                    .values_mut()
                    .find_map(|page| page.entries.remove(&id));
                let added_at = previous.as_ref().map_or(at, |entry| entry.added_at);
                let confirmed_at = if confirmed {
                    Some(at)
                } else {
                    previous.and_then(|entry| entry.confirmed_at)
                };
                self.topics
                    .get_mut(&topic)
                    .unwrap_or_else(|| panic!("Validated topic disappeared"))
                    .entries
                    .insert(
                        id,
                        MemoryEntry {
                            content,
                            added_at,
                            revised_at: at,
                            confirmed_at,
                        },
                    );
            }
            MemoryEdit::Disable { id } => {
                let entry = self
                    .topics
                    .values_mut()
                    .find_map(|topic| topic.entries.get_mut(&id))
                    .ok_or_else(|| invalid("记忆条目不存在"))?;
                entry.content.status = MemoryStatus::Disabled;
                entry.revised_at = at;
            }
        }
        Ok(())
    }

    fn validate(&self) -> io::Result<()> {
        let mut ids = std::collections::BTreeSet::new();
        for (id, topic) in &self.topics {
            if !valid_topic_id(id)
                || topic.title.trim().is_empty()
                || topic.summary.trim().is_empty()
            {
                return Err(invalid(format!("无效的记忆主题 {id}")));
            }
            let mut links = std::collections::BTreeSet::new();
            for link in &topic.links {
                if link == id || !self.topics.contains_key(link) || !links.insert(link) {
                    return Err(invalid(format!("主题 {id} 包含无效链接 {link}")));
                }
            }
            for (id, entry) in &topic.entries {
                let content = &entry.content;
                let invalid_window = content
                    .starts_at
                    .zip(content.ends_at)
                    .is_some_and(|(start, end)| start >= end);
                if id.is_nil()
                    || !ids.insert(id)
                    || [&content.title, &content.body, &content.situation]
                        .iter()
                        .any(|text| text.trim().is_empty())
                    || invalid_window
                    || entry.added_at > entry.revised_at
                    || entry
                        .confirmed_at
                        .is_some_and(|time| time < entry.added_at || time > entry.revised_at)
                {
                    return Err(invalid(format!("无效的记忆条目 {id}")));
                }
            }
        }
        Ok(())
    }
}

impl MemoryContent {
    fn is_active(&self, at: u64) -> bool {
        self.status == MemoryStatus::Active && self.applies_at(at)
    }

    fn applies_at(&self, at: u64) -> bool {
        self.starts_at.is_none_or(|start| at >= start) && self.ends_at.is_none_or(|end| at < end)
    }
}

fn valid_topic_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 80
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn invalid(reason: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason.into())
}
