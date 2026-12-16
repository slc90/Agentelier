use super::{ToolDefinition, ToolResult, media_path};
use agentelier_agent_context::ViewDetail;
use agentelier_agent_session_store::{TaskExecution, TaskResources, ToolAttachment};
use agentelier_agent_turns::ToolInvocation;
use image::{
    DynamicImage, ImageDecoder, ImageFormat, ImageReader, codecs::png::PngEncoder,
    imageops::FilterType, metadata::Orientation,
};
use serde::Deserialize;
use serde_json::json;
use std::{
    fs::File,
    io::{Cursor, Read},
    panic::catch_unwind,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio_util::sync::CancellationToken;

const MAX_IMAGE_MIB: u64 = 79;
const MAX_IMAGE_BYTES: u64 = MAX_IMAGE_MIB * 1024 * 1024;
const MAX_DECODED_PIXELS: u64 = 10_240_000;
const MAX_ATTACHMENT_EDGE: u32 = 2048;

pub(super) fn definition(root: &Path) -> ToolDefinition {
    let root = root.to_owned();
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": "view_image", "async": true, "strict": false,
            "description": "Read a local PNG/JPEG/GIF/WebP (absolute, session-relative or data/lumi_space/collection/...).",
            "parameters": {
                "type": "object", "required": ["path"], "additionalProperties": false,
                "properties": {
                    "path": {"type": "string"},
                    "detail": {"type":"string","enum":["auto","original"],"description":"Use auto for overall review and comparisons. Use original for fine detail. Large images and batches can be recompressed or resized. Reuse recent views and crop small areas for close inspection."},
                    "crop": {
                        "type":"object","additionalProperties":false,
                        "description":"Read only this rectangle. Use pixels of the upright source (source_width, source_height), origin at top left, not the scaled preview. Defaults to original detail when cropped.",
                        "required":["x","y","width","height"],
                        "properties":{
                            "x":{"type":"integer","minimum":0},
                            "y":{"type":"integer","minimum":0},
                            "width":{"type":"integer","minimum":1},
                            "height":{"type":"integer","minimum":1}
                        }
                    }
                }
            }
        }),
        run: Arc::new(move |invocation, cancel, _| {
            let root = root.clone();
            Box::pin(async move {
                tokio::task::spawn_blocking(move || read(invocation, &cancel, &root))
                    .await
                    .unwrap_or_else(|error| panic!("Image worker failed: {error}"))
            })
        }),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    path: PathBuf,
    detail: Option<ViewDetail>,
    crop: Option<Crop>,
}

#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Crop {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

impl Crop {
    fn extract(&self, image: &DynamicImage) -> Result<DynamicImage, String> {
        let (w, h) = (image.width(), image.height());
        if self.width == 0
            || self.height == 0
            || self.x.checked_add(self.width).is_none_or(|right| right > w)
            || self
                .y
                .checked_add(self.height)
                .is_none_or(|bottom| bottom > h)
        {
            return Err(format!(
                "裁剪区域须有正宽高，且完全位于转正后的 {w} × {h} 原图内。"
            ));
        }
        Ok(image.crop_imm(self.x, self.y, self.width, self.height))
    }
}

fn read(invocation: ToolInvocation, cancel: &CancellationToken, root: &Path) -> ToolResult {
    let result = (|| {
        let arguments: Arguments =
            serde_json::from_str(&invocation.arguments).map_err(|error| error.to_string())?;
        let path = media_path(root, invocation.task.directory.as_deref(), &arguments.path)?;
        if cancel.is_cancelled() {
            return Err("图像读取已取消。".to_owned());
        }
        let metadata = path.metadata().map_err(|error| error.to_string())?;
        if !metadata.is_file() {
            return Err("图像路径须指向普通文件。".to_owned());
        }
        if metadata.len() > MAX_IMAGE_BYTES {
            return Err(format!("输入图像超过 {MAX_IMAGE_MIB} MiB。"));
        }
        let file = File::open(path).map_err(|error| error.to_string())?;
        let (mut image, source, bytes) = read_source(file)?;
        let (source_width, source_height) = (image.width(), image.height());
        let detail = arguments.detail.unwrap_or(if arguments.crop.is_some() {
            ViewDetail::Original
        } else {
            ViewDetail::Auto
        });
        if let Some(crop) = &arguments.crop {
            image = crop.extract(&image)?;
        }
        if detail == ViewDetail::Auto && image.width().max(image.height()) > MAX_ATTACHMENT_EDGE {
            image = image.resize(
                MAX_ATTACHMENT_EDGE,
                MAX_ATTACHMENT_EDGE,
                FilterType::Triangle,
            );
        }
        // Reusing the file after cropping would send pixels outside the requested area.
        let full_source = arguments.crop.is_none().then_some(bytes);
        let attachment = encode_attachment(&mut image, source, full_source, detail)?;
        let mut details = json!({
            "source_width": source_width,
            "source_height": source_height,
            "width": image.width(),
            "height": image.height(),
            "mime": attachment.mime,
            "detail": detail,
        });
        if let Some(crop) = &arguments.crop {
            details["crop"] = json!(crop);
        }
        tracing::debug!(
            width = image.width(),
            height = image.height(),
            original = detail == ViewDetail::Original,
            cropped = arguments.crop.is_some(),
            mime = attachment.mime,
            bytes = attachment.bytes.len(),
            "已编码看图附件"
        );
        Ok((details, attachment))
    })();
    let (execution, text, attachments) = if cancel.is_cancelled() {
        (
            TaskExecution::Cancelled,
            json!({"error": "图像读取已取消。"}),
            Vec::new(),
        )
    } else {
        match result {
            Ok((details, image)) => (TaskExecution::Succeeded, details, vec![image]),
            Err(error) => (TaskExecution::Failed, json!({"error": error}), Vec::new()),
        }
    };
    ToolResult {
        execution,
        resources: TaskResources::None,
        text: text.to_string(),
        attachments,
    }
}

fn encode_attachment(
    image: &mut DynamicImage,
    source: ImageFormat,
    bytes: Option<Vec<u8>>,
    detail: ViewDetail,
) -> Result<ToolAttachment, String> {
    if detail == ViewDetail::Original
        && source == ImageFormat::Jpeg
        && let Some(bytes) = bytes
        && plain_jpeg(&bytes)
    {
        return detail.fit(
            image,
            Some(ToolAttachment {
                mime: source.to_mime_type().to_owned(),
                bytes,
            }),
        );
    }
    if detail == ViewDetail::Auto && matches!(source, ImageFormat::Jpeg | ImageFormat::WebP) {
        return detail.fit(image, None);
    }
    let mut bytes = Vec::new();
    image
        .write_with_encoder(PngEncoder::new(&mut bytes))
        .map_err(|error| format!("无法编码工具附件：{error}"))?;
    detail.fit(
        image,
        Some(ToolAttachment {
            mime: ImageFormat::Png.to_mime_type().to_owned(),
            bytes,
        }),
    )
}

fn plain_jpeg(bytes: &[u8]) -> bool {
    // Keep only the standard thumbnail-free JFIF and Adobe color headers.
    // EXIF orientation, comments, other application data or extra images
    // require the decoded pixels so private metadata never travels with them.
    let Some(body) = bytes
        .strip_prefix(b"\xff\xd8")
        .and_then(|body| body.strip_suffix(b"\xff\xd9"))
    else {
        return false;
    };
    body.windows(2)
        .enumerate()
        .all(|(offset, marker)| match marker {
            [0xff, 0xe0] => matches!(
                body[offset..].strip_prefix(b"\xff\xe0\x00\x10JFIF\0"),
                Some([_, _, _, _, _, _, _, 0, 0, ..])
            ),
            [0xff, 0xee] => matches!(
                body[offset..].strip_prefix(b"\xff\xee\x00\x0eAdobe"),
                Some([_, _, _, _, _, _, 0..=2, ..])
            ),
            [0xff, 0xd8 | 0xd9 | 0xe1..=0xef | 0xfe] => false,
            _ => true,
        })
}

pub(super) fn read_pixels(file: impl Read) -> Result<(DynamicImage, ImageFormat), String> {
    read_source(file).map(|(image, format, _)| (image, format))
}

fn read_source(file: impl Read) -> Result<(DynamicImage, ImageFormat, Vec<u8>), String> {
    let mut bytes = Vec::new();
    file.take(MAX_IMAGE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_IMAGE_BYTES {
        return Err(format!("输入图像超过 {MAX_IMAGE_MIB} MiB。"));
    }
    let (image, format) = catch_unwind(|| decode_image(&bytes))
        .map_err(|_| "解码器拒绝了损坏的图像数据。".to_owned())??;
    Ok((image, format, bytes))
}

fn decode_image(bytes: &[u8]) -> Result<(DynamicImage, ImageFormat), String> {
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| error.to_string())?;
    let source = reader
        .format()
        .ok_or_else(|| "无法识别图像格式。".to_owned())?;
    if !matches!(
        source,
        ImageFormat::Png | ImageFormat::Gif | ImageFormat::Jpeg | ImageFormat::WebP
    ) {
        return Err(format!("不支持的图像格式：{source:?}。"));
    }
    let mut decoder = reader.into_decoder().map_err(|error| error.to_string())?;
    let (width, height) = decoder.dimensions();
    let pixels = u64::from(width) * u64::from(height);
    if pixels > MAX_DECODED_PIXELS {
        return Err(format!(
            "原图共有 {pixels} 像素，超过 {MAX_DECODED_PIXELS} 像素的上限。"
        ));
    }
    let orientation = if source == ImageFormat::Jpeg {
        decoder.orientation().map_err(|error| error.to_string())?
    } else {
        Orientation::NoTransforms
    };
    let mut image = DynamicImage::from_decoder(decoder).map_err(|error| error.to_string())?;
    image.apply_orientation(orientation);
    Ok((image, source))
}
