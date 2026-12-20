use super::{InputItem, RequestPayload};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashSet;

// Keep at least one full batch of new views, including the data URL prefixes.
const RETRY_VIEW_BYTES: usize = 1024 * 1024;

pub(crate) trait ResponseBody: Serialize + Sync + Sized {
    fn with_fewer_views(&self) -> Option<Self>;
}

impl ResponseBody for Value {
    fn with_fewer_views(&self) -> Option<Self> {
        None
    }
}

impl RequestPayload<'_> {
    pub(super) fn view_sizes(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        let mut calls = HashSet::new();
        self.input
            .iter()
            .enumerate()
            .filter_map(move |(index, item)| {
                let InputItem::Model(item) = item else {
                    return None;
                };
                let id = item["call_id"].as_str()?;
                if item["type"] == "function_call" && item["name"] == "view_image" {
                    calls.insert(id);
                } else if item["type"] == "function_call_output"
                    && calls.remove(id)
                    && let Some(parts) = item["output"].as_array()
                    && let Some(url) = parts.get(1).and_then(|part| part["image_url"].as_str())
                {
                    return Some((index, url.len()));
                }
                None
            })
    }
}

impl ResponseBody for RequestPayload<'_> {
    fn with_fewer_views(&self) -> Option<Self> {
        let views: Vec<_> = self.view_sizes().collect();
        let mut remaining = RETRY_VIEW_BYTES;
        let mut reduced = None;
        for (index, bytes) in views.into_iter().rev() {
            if bytes <= remaining {
                remaining -= bytes;
                continue;
            }
            remaining = 0;
            let copy = reduced.get_or_insert_with(|| self.clone());
            let InputItem::Model(item) = &mut copy.input[index] else {
                unreachable!("View output is not a model item at {index}");
            };
            let text = item["output"][0]["text"]
                .as_str()
                .unwrap_or_else(|| panic!("Missing view receipt at input {index}"));
            let receipt = format!("{text}\n[Earlier image omitted for upload retry.]");
            item.to_mut()["output"] = Value::String(receipt);
        }
        reduced
    }
}
