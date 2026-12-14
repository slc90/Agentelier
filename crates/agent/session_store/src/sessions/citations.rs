use super::{AssistantMessage, Reply};
use std::ops::Range;

pub struct WebCitation<'a> {
    pub range: Range<usize>,
    pub url: &'a str,
    pub title: &'a str,
}

impl Reply {
    pub fn web_citations(&self, message: &AssistantMessage) -> Vec<WebCitation<'_>> {
        let Some(parts) = message
            .output_index
            .and_then(|index| self.context_items().get(index))
            .filter(|item| item["type"] == "message" && item["role"] == "assistant")
            .and_then(|item| item["content"].as_array())
        else {
            return Vec::new();
        };
        if !parts.iter().any(|part| {
            part["annotations"]
                .as_array()
                .is_some_and(|list| !list.is_empty())
        }) {
            return Vec::new();
        }
        let mut citations = Vec::new();
        let mut base = 0;
        for part in parts {
            let Some(text) = part["text"].as_str().or_else(|| part["refusal"].as_str()) else {
                continue;
            };
            if !message.text[base..].starts_with(text) {
                return Vec::new();
            }
            if let Some(annotations) = part["annotations"]
                .as_array()
                .filter(|list| !list.is_empty())
            {
                // The service counts Unicode characters within each part. Markdown uses byte offsets.
                let offsets: Vec<_> = text
                    .char_indices()
                    .map(|(offset, _)| base + offset)
                    .chain(std::iter::once(base + text.len()))
                    .collect();
                citations.extend(annotations.iter().filter_map(|annotation| {
                    if annotation["type"] != "url_citation" {
                        return None;
                    }
                    let offset = |field: &str| {
                        let index = usize::try_from(annotation[field].as_u64()?).ok()?;
                        offsets.get(index).copied()
                    };
                    let range = offset("start_index")?..offset("end_index")?;
                    (range.start <= range.end).then_some(WebCitation {
                        range,
                        url: annotation["url"].as_str()?,
                        title: annotation["title"].as_str().unwrap_or_default(),
                    })
                }));
            }
            base += text.len();
        }
        citations.sort_by_key(|citation| citation.range.start);
        citations
    }
}
