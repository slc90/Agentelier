use super::{Memory, MemoryStatus, MemoryWiki};
use agentelier_agent_records::now;
use serde_json::json;
use std::sync::Arc;

const MAX_SUMMARY_BYTES: usize = 8 * 1024;
const MAX_LABEL_CHARS: usize = 80;
const MAX_SITUATION_CHARS: usize = 160;
const OMITTED: &str = "More entries are available through the memory_inspect index.\n";

pub(super) struct PublishedSummary {
    starts_at: u64,
    ends_at: Option<u64>,
    rows: Arc<[String]>,
}

impl PublishedSummary {
    pub(super) fn build(wiki: &MemoryWiki, at: u64) -> Self {
        let mut starts_at = 0;
        let mut ends_at = None;
        let mut rows = Vec::new();
        let mut bytes = 0;
        let mut omitted = false;
        for (slug, topic) in &wiki.topics {
            for (id, entry) in &topic.entries {
                let content = &entry.content;
                if content.status != MemoryStatus::Active {
                    continue;
                }
                for boundary in [content.starts_at, content.ends_at].into_iter().flatten() {
                    if boundary <= at {
                        starts_at = starts_at.max(boundary);
                    } else {
                        ends_at = Some(ends_at.map_or(boundary, |end: u64| end.min(boundary)));
                    }
                }
                if omitted || !content.applies_at(at) {
                    continue;
                }
                let line = json!({
                    "type": "memory_index_entry",
                    "topic": slug,
                    "topic_title": excerpt(&topic.title, MAX_LABEL_CHARS),
                    "id": id,
                    "title": excerpt(&content.title, MAX_LABEL_CHARS),
                    "situation": excerpt(&content.situation, MAX_SITUATION_CHARS),
                })
                .to_string();
                let row = format!("{line}\n");
                if bytes + row.len() + OMITTED.len() > MAX_SUMMARY_BYTES {
                    rows.push(OMITTED.to_owned());
                    omitted = true;
                } else {
                    bytes += row.len();
                    rows.push(row);
                }
            }
        }
        Self {
            starts_at,
            ends_at,
            rows: rows.into(),
        }
    }

    pub(super) fn covers(&self, at: u64) -> bool {
        self.starts_at <= at && self.ends_at.is_none_or(|end| at < end)
    }

    pub(super) fn replace(&mut self, wiki: &MemoryWiki, at: u64) {
        let mut next = Self::build(wiki, at);
        if self.rows == next.rows {
            next.rows.clone_from(&self.rows);
        }
        *self = next;
    }
}

impl Memory {
    pub fn chat_snapshot(&self) -> (Arc<MemoryWiki>, Arc<[String]>, u64) {
        let mut published = self.published();
        let at = now();
        let wiki = Arc::clone(&published.wiki);
        if !published.summary.covers(at) {
            published.summary.replace(&wiki, at);
        }
        (wiki, Arc::clone(&published.summary.rows), at)
    }
}

fn excerpt(text: &str, limit: usize) -> String {
    text.chars()
        .take(limit)
        .map(|character| {
            if character.is_whitespace() {
                ' '
            } else {
                character
            }
        })
        .collect()
}
