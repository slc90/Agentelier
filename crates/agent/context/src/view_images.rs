use agentelier_agent_session_store::ToolAttachment;
use image::{DynamicImage, imageops::FilterType};

const PNG_THRESHOLD: usize = 384 * 1024;
const PREVIEW_EDGE: u32 = 1024;
const WEBP_QUALITY: f32 = 85.0;
const WEBP_METHOD: i32 = 3;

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
