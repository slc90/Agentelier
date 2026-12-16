use agentelier_agent_session_store::ToolAttachment;
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{DynamicImage, imageops::FilterType};
use serde_json::Value;

use crate::estimate;

pub(crate) const TOOL: &str = "view_image";
const PNG_THRESHOLD: usize = 384 * 1024;
const PREVIEW_EDGE: u32 = 1024;
const WEBP_QUALITY: f32 = 85.0;
const WEBP_METHOD: i32 = 3;
const HISTORY_BYTES: usize = 1024 * 1024;
const RETAIN_BYTES: usize = HISTORY_BYTES / 2;
const PNG_PREFIX: &str = "data:image/png;base64,";

pub fn view_image_preview(
    image: &mut DynamicImage,
    png_bytes: usize,
) -> Result<Option<ToolAttachment>, String> {
    // Flat artwork and text usually compress well as PNG. Keep their edges lossless.
    let pixels = image.width() as usize * image.height() as usize;
    if png_bytes <= PNG_THRESHOLD
        || png_bytes < pixels
        || (image.color().has_alpha() && image.to_rgba8().pixels().any(|pixel| pixel[3] != u8::MAX))
    {
        return Ok(None);
    }
    let mut config = webp::WebPConfig::new()
        .unwrap_or_else(|_| panic!("Unable to initialize WebP preview encoder"));
    config.quality = WEBP_QUALITY;
    config.method = WEBP_METHOD;
    let resized = (image.width().max(image.height()) > PREVIEW_EDGE)
        .then(|| image.resize(PREVIEW_EDGE, PREVIEW_EDGE, FilterType::Triangle));
    let rgb = resized.as_ref().unwrap_or(image).to_rgb8();
    let encoded = webp::Encoder::from_rgb(&rgb, rgb.width(), rgb.height())
        .encode_advanced(&config)
        .map_err(|error| format!("无法编码看图预览：{error:?}"))?;
    if encoded.len() >= png_bytes {
        return Ok(None);
    }
    if let Some(resized) = resized {
        *image = resized;
    }
    Ok(Some(ToolAttachment {
        mime: "image/webp".to_owned(),
        bytes: encoded.to_vec(),
    }))
}

// Old journals and delegated checkpoints both contain the pre-preview tool output.
// Change only the request projection, never the attachment used for local replay.
pub(crate) fn prepare(item: &mut Value) {
    let parts = item["output"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("View image result has no content array"));
    let [text, image] = parts.as_mut_slice() else {
        return;
    };
    let Some(data) = image["image_url"]
        .as_str()
        .and_then(|url| url.strip_prefix(PNG_PREFIX))
    else {
        return;
    };
    if data.len() <= PNG_THRESHOLD {
        return;
    }
    let Some(mut details) = text["text"]
        .as_str()
        .and_then(|value| serde_json::from_str::<Value>(value).ok())
    else {
        return;
    };
    if details.get("detail").is_some() || details["mime"] != "image/png" {
        return;
    }
    let bytes = STANDARD
        .decode(data)
        .unwrap_or_else(|error| panic!("Invalid stored view image: {error}"));
    let mut decoded = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
        .unwrap_or_else(|error| panic!("Invalid stored view PNG: {error}"));
    if let Some(preview) = view_image_preview(&mut decoded, bytes.len())
        .unwrap_or_else(|error| panic!("Failed to prepare stored view image: {error}"))
    {
        image["image_url"] = Value::String(format!(
            "data:{};base64,{}",
            preview.mime,
            STANDARD.encode(&preview.bytes)
        ));
        details["mime"] = Value::String(preview.mime);
        details["width"] = decoded.width().into();
        details["height"] = decoded.height().into();
        details["detail"] = Value::String("auto".to_owned());
        text["text"] = Value::String(details.to_string());
        tracing::debug!(
            source_bytes = bytes.len(),
            preview_bytes = preview.bytes.len(),
            "已为历史看图结果生成预览"
        );
    }
}

fn bytes(item: &Value) -> usize {
    item["output"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|part| part["image_url"].as_str())
        .map(str::len)
        .sum()
}

pub(crate) fn retire(items: &mut [Value], indices: &mut Vec<usize>, tokens: &mut u64) -> bool {
    let mut total: usize = indices.iter().map(|&i| bytes(&items[i])).sum();
    if total <= HISTORY_BYTES {
        return false;
    }
    // Retire a batch only after a successful response. Rewriting the prefix for
    // every observation would force the next WebSocket request to resend it.
    let before = total;
    let mut count = 0;
    for &index in indices.iter() {
        let item = &mut items[index];
        let size = bytes(item);
        if total <= RETAIN_BYTES || (size == total && size <= HISTORY_BYTES) {
            break;
        }
        total -= size;
        let text = item["output"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("View image output has no receipt text"));
        *tokens -= estimate::item_tokens(item);
        item["output"] = Value::String(format!(
            "{text}\n[Image previously viewed. Use view_image again with the original call's path for pixels.]"
        ));
        *tokens += estimate::item_tokens(item);
        count += 1;
    }
    indices.drain(..count);
    tracing::debug!(
        count,
        before,
        retained_bytes = total,
        "已缩减交付过的看图历史"
    );
    true
}
