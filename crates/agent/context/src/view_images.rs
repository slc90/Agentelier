use agentelier_agent_session_store::{MessageId, ToolAttachment};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{DynamicImage, imageops::FilterType};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::estimate;

pub(crate) const TOOL: &str = "view_image";
const AUTO_BYTES: usize = 384 * 1024;
const ORIGINAL_BYTES: usize = 1024 * 1024;
const BATCH_BYTES: usize = 1024 * 1024;
const WEBP_MAX_EDGE: u32 = 16_383;
const WEBP_QUALITY: f32 = 85.0;
const REDUCED_QUALITY: f32 = 72.0;
const MAX_RESIZE_RATIO: f64 = 0.9;
const WEBP_METHOD: i32 = 3;
const HISTORY_BYTES: usize = 1024 * 1024;
const KEEP_VIEWS: usize = 4;
const HISTORY_IMAGE_BYTES: usize = HISTORY_BYTES / KEEP_VIEWS;
const HISTORY_EDGE: u32 = 640;
const HISTORY_QUALITY: f32 = 75.0;
const WEBP_PREFIX: &str = "data:image/webp;base64,";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ViewDetail {
    Auto,
    Original,
}

impl ViewDetail {
    pub fn fit(
        self,
        image: &mut DynamicImage,
        candidate: Option<ToolAttachment>,
    ) -> Result<ToolAttachment, String> {
        let limit = match self {
            Self::Auto => AUTO_BYTES,
            Self::Original => ORIGINAL_BYTES,
        };
        if let Some(attachment) = candidate
            && attachment.bytes.len() <= limit
        {
            return Ok(attachment);
        }
        let bytes = bounded_webp(image, limit.min(webp_capacity(BATCH_BYTES)), WEBP_QUALITY)?;
        Ok(ToolAttachment {
            mime: "image/webp".to_owned(),
            bytes,
        })
    }
}

// Base64 pads each group of three input bytes to four characters.
fn webp_capacity(url_bytes: usize) -> usize {
    url_bytes.saturating_sub(WEBP_PREFIX.len()) / 4 * 3
}

fn bounded_webp(image: &mut DynamicImage, limit: usize, quality: f32) -> Result<Vec<u8>, String> {
    if image.width().max(image.height()) > WEBP_MAX_EDGE {
        *image = image.resize(WEBP_MAX_EDGE, WEBP_MAX_EDGE, FilterType::Triangle);
    }
    let mut quality = quality;
    loop {
        let encoded = webp_preview(image, quality)?;
        if encoded.len() <= limit {
            return Ok(encoded);
        }
        if quality > REDUCED_QUALITY {
            quality = REDUCED_QUALITY;
            continue;
        }
        let edge = image.width().max(image.height());
        if edge <= 1 {
            return Err("本批看图数量过多，无法在上传限制内保留图片。".to_owned());
        }
        let scale = (limit as f64 / encoded.len() as f64)
            .sqrt()
            .min(MAX_RESIZE_RATIO);
        let next = ((edge as f64 * scale) as u32).max(1);
        *image = image.resize(next, next, FilterType::Triangle);
    }
}

fn webp_preview(image: &DynamicImage, quality: f32) -> Result<Vec<u8>, String> {
    let mut config = webp::WebPConfig::new()
        .unwrap_or_else(|_| panic!("Unable to initialize WebP preview encoder"));
    config.quality = quality;
    config.method = WEBP_METHOD;
    let rgba = image.to_rgba8();
    webp::Encoder::from_rgba(&rgba, rgba.width(), rgba.height())
        .encode_advanced(&config)
        .map(|encoded| encoded.to_vec())
        .map_err(|error| format!("无法编码看图预览：{error:?}"))
}

fn image_url(item: &Value) -> &str {
    item["output"][1]["image_url"]
        .as_str()
        .unwrap_or_else(|| panic!("View image output has no image URL"))
}

fn image_details(item: &Value) -> Value {
    let text = item["output"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("View image output has no receipt text"));
    serde_json::from_str(text).unwrap_or_else(|error| panic!("Invalid view image receipt: {error}"))
}

fn url_limit(item: &Value) -> usize {
    let url = image_url(item);
    let (header, data) = url
        .split_once(',')
        .unwrap_or_else(|| panic!("View image output has no inline image"));
    let auto_limit = AUTO_BYTES.div_ceil(3) * 4;
    if data.len() <= auto_limit || image_details(item)["detail"] == "original" {
        url.len()
    } else {
        header.len() + 1 + auto_limit
    }
}

#[derive(Clone, Copy)]
enum Preview {
    Batch,
    History,
}

fn resize_output(item: &mut Value, limit: usize, mode: Preview) -> Result<(), String> {
    let (_, data) = image_url(item)
        .split_once(',')
        .unwrap_or_else(|| panic!("View image output has no inline image"));
    let bytes = STANDARD
        .decode(data)
        .unwrap_or_else(|error| panic!("Invalid view image data: {error}"));
    let mut image = image::load_from_memory(&bytes)
        .unwrap_or_else(|error| panic!("Invalid view image attachment: {error}"));
    let quality = match mode {
        Preview::Batch => WEBP_QUALITY,
        Preview::History => {
            if image.width().max(image.height()) > HISTORY_EDGE {
                image = image.thumbnail(HISTORY_EDGE, HISTORY_EDGE);
            }
            HISTORY_QUALITY
        }
    };
    let encoded = bounded_webp(&mut image, webp_capacity(limit), quality)?;
    let url = format!("{WEBP_PREFIX}{}", STANDARD.encode(encoded));
    assert!(
        url.len() <= limit,
        "View image preview exceeded its requested limit"
    );
    if matches!(mode, Preview::Batch) && item["output"][2].is_null() {
        let mut details = image_details(item);
        details["width"] = image.width().into();
        details["height"] = image.height().into();
        details["mime"] = "image/webp".into();
        item["output"][0]["text"] = Value::String(details.to_string());
    } else {
        let parts = item["output"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("View image result has no content array"));
        parts.truncate(2);
        parts.push(serde_json::json!({
            "type": "input_text",
            "text": format!(
                "[History preview: {} × {} WebP. The preceding metadata describes the full attachment.]",
                image.width(), image.height()
            ),
        }));
    }
    item["output"][1]["image_url"] = Value::String(url);
    Ok(())
}

// Concurrent tools finish independently. Allocate at the request boundary so a small
// image keeps its size and each larger image gets a share of the remaining budget.
pub(crate) fn prepare_batch(items: &mut [Value], indices: &[usize], tokens: &mut u64) -> bool {
    if indices.is_empty() {
        return false;
    }
    let mut batch: Vec<_> = indices.iter().map(|&i| (url_limit(&items[i]), i)).collect();
    batch.sort_unstable();
    let mut remaining = BATCH_BYTES;
    let mut resized = 0;
    let mut omitted = 0;
    for (position, (requested, index)) in batch.into_iter().enumerate() {
        let limit = requested.min(remaining / (indices.len() - position));
        let item = &mut items[index];
        if image_url(item).len() > limit {
            *tokens -= estimate::item_tokens(item);
            if let Err(error) = resize_output(item, limit, Preview::Batch) {
                item["output"] = Value::String(format!("[Image unavailable: {error}]"));
                *tokens += estimate::item_tokens(item);
                omitted += 1;
                continue;
            }
            *tokens += estimate::item_tokens(item);
            resized += 1;
        }
        remaining -= image_url(item).len();
    }
    if resized + omitted == 0 {
        return false;
    }
    tracing::debug!(
        images = indices.len(),
        resized,
        omitted,
        image_url_bytes = BATCH_BYTES - remaining,
        "已按本次请求限额调整新增看图结果"
    );
    true
}

#[derive(Debug)]
pub(crate) enum Boundary {
    Completed,
    Replay(MessageId),
    Stopped,
}

pub(crate) fn shrink(
    items: &mut [Value],
    indices: &mut Vec<usize>,
    tokens: &mut u64,
    boundary: Boundary,
) -> bool {
    let before: usize = indices.iter().map(|&i| image_url(&items[i]).len()).sum();
    if before <= HISTORY_BYTES {
        return false;
    }
    // Dropping the entire last batch makes comparisons across calls impossible.
    let count = match boundary {
        Boundary::Completed | Boundary::Replay(_) => indices.len().saturating_sub(KEEP_VIEWS),
        Boundary::Stopped => 0,
    };
    for index in indices.drain(..count) {
        let item = &mut items[index];
        let text = item["output"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("View image output has no receipt text"));
        *tokens -= estimate::item_tokens(item);
        item["output"] = Value::String(format!("{text}\n[Image previously viewed.]"));
        *tokens += estimate::item_tokens(item);
    }
    let mut previews = 0;
    let mut retained_bytes = 0;
    let limit = HISTORY_IMAGE_BYTES.min(HISTORY_BYTES / indices.len());
    for &index in indices.iter() {
        let item = &mut items[index];
        if image_url(item).len() > limit {
            *tokens -= estimate::item_tokens(item);
            resize_output(item, limit, Preview::History)
                .unwrap_or_else(|error| panic!("Failed to encode view history: {error}"));
            *tokens += estimate::item_tokens(item);
            previews += 1;
        }
        retained_bytes += image_url(item).len();
    }
    if count == 0 && previews == 0 {
        return false;
    }
    tracing::debug!(
        ?boundary,
        count,
        previews,
        retained_images = indices.len(),
        before,
        retained_bytes,
        "已缩减看图历史"
    );
    true
}
