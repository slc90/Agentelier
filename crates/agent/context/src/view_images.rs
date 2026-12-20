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
const PREVIEW_METHOD: i32 = 3;
const FAST_LOSSLESS_METHOD: i32 = 1;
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
            if self == Self::Auto
                && attachment.mime == "image/png"
                && matches!(
                    image.color(),
                    image::ColorType::Rgb8
                        | image::ColorType::Rgba8
                        | image::ColorType::L8
                        | image::ColorType::La8
                )
            {
                let bytes = encode_webp(image, WebpMode::Lossless)?;
                if bytes.len() < attachment.bytes.len() {
                    return Ok(ToolAttachment {
                        mime: "image/webp".to_owned(),
                        bytes,
                    });
                }
            }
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
        let encoded = encode_webp(image, WebpMode::Preview(quality))?;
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

enum WebpMode {
    Lossless,
    Preview(f32),
}

fn encode_webp(image: &DynamicImage, mode: WebpMode) -> Result<Vec<u8>, String> {
    let mut config = webp::WebPConfig::new()
        .unwrap_or_else(|_| panic!("Unable to initialize WebP preview encoder"));
    match mode {
        WebpMode::Lossless => {
            // Lossless WebP otherwise discards RGB under fully transparent pixels.
            config.method = FAST_LOSSLESS_METHOD;
            config.lossless = 1;
            config.exact = 1;
        }
        WebpMode::Preview(quality) => {
            config.method = PREVIEW_METHOD;
            config.quality = quality;
        }
    }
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

fn resize_output(item: &mut Value, limit: usize) -> Result<(), String> {
    let (_, data) = image_url(item)
        .split_once(',')
        .unwrap_or_else(|| panic!("View image output has no inline image"));
    let bytes = STANDARD
        .decode(data)
        .unwrap_or_else(|error| panic!("Invalid view image data: {error}"));
    let mut image = image::load_from_memory(&bytes)
        .unwrap_or_else(|error| panic!("Invalid view image attachment: {error}"));
    let encoded = bounded_webp(&mut image, webp_capacity(limit), WEBP_QUALITY)?;
    let url = format!("{WEBP_PREFIX}{}", STANDARD.encode(encoded));
    assert!(
        url.len() <= limit,
        "View image preview exceeded its requested limit"
    );
    let mut details = image_details(item);
    details["width"] = image.width().into();
    details["height"] = image.height().into();
    details["mime"] = "image/webp".into();
    item["output"][0]["text"] = Value::String(details.to_string());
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
            if let Err(error) = resize_output(item, limit) {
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

pub(crate) enum Boundary {
    Live,
    Replay(MessageId),
}
