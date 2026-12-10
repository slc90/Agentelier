use super::{ToolDefinition, ToolResult, resolve_path};
use agentelier_agent_session_store::{TaskExecution, TaskResources, ToolAttachment};
use agentelier_agent_turns::ToolInvocation;
use image::{
    DynamicImage, ImageDecoder, ImageFormat, ImageReader,
    codecs::{jpeg::JpegEncoder, png::PngEncoder},
    imageops::FilterType,
    metadata::Orientation,
};
use serde::Deserialize;
use serde_json::json;
use std::{
    fs::File,
    io::{Cursor, Read},
    panic::catch_unwind,
    path::PathBuf,
    sync::Arc,
};
use tokio_util::sync::CancellationToken;

const MAX_IMAGE_MIB: u64 = 79;
const MAX_IMAGE_BYTES: u64 = MAX_IMAGE_MIB * 1024 * 1024;
const MAX_DECODED_PIXELS: u64 = 10_240_000;
const MAX_ATTACHMENT_EDGE: u32 = 2048;
const JPEG_QUALITY: u8 = 90;

pub(super) fn definition() -> ToolDefinition {
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": "view_image", "async": true, "strict": false,
            "description": "Read a local PNG, JPEG, GIF, or WebP image into the model context as a static PNG or JPEG.",
            "parameters": {
                "type": "object", "required": ["path"], "additionalProperties": false,
                "properties": {"path": {"type": "string", "description": "Absolute image path, or a path relative to the session directory when set."}}
            }
        }),
        run: Arc::new(|invocation, cancel, _| {
            Box::pin(async move {
                tokio::task::spawn_blocking(move || read(invocation, &cancel))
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
}

fn read(invocation: ToolInvocation, cancel: &CancellationToken) -> ToolResult {
    let result = (|| {
        let arguments: Arguments =
            serde_json::from_str(&invocation.arguments).map_err(|error| error.to_string())?;
        let path = resolve_path(invocation.task.directory.as_deref(), &arguments.path)
            .ok_or_else(|| "图像路径必须是绝对路径，或相对于会话工作目录的路径".to_owned())?;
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
        let mut bytes = Vec::new();
        File::open(path)
            .map_err(|error| error.to_string())?
            .take(MAX_IMAGE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        if bytes.len() as u64 > MAX_IMAGE_BYTES {
            return Err(format!("输入图像超过 {MAX_IMAGE_MIB} MiB。"));
        }
        let (image, encoding) = catch_unwind(|| decode_image(&bytes))
            .map_err(|_| "解码器拒绝了损坏的图像数据。".to_owned())??;
        drop(bytes);
        let image = if image.width().max(image.height()) > MAX_ATTACHMENT_EDGE {
            image.resize(
                MAX_ATTACHMENT_EDGE,
                MAX_ATTACHMENT_EDGE,
                FilterType::Triangle,
            )
        } else {
            image
        };
        let mime = encoding.mime();
        let details = json!({
            "width": image.width(),
            "height": image.height(),
            "mime": mime,
        });
        let mut encoded = Vec::new();
        match encoding {
            AttachmentEncoding::Png => image.write_with_encoder(PngEncoder::new(&mut encoded)),
            AttachmentEncoding::Jpeg => {
                image.write_with_encoder(JpegEncoder::new_with_quality(&mut encoded, JPEG_QUALITY))
            }
        }
        .map_err(|error| format!("无法编码工具附件：{error}"))?;
        if encoded.len() as u64 > MAX_IMAGE_BYTES {
            return Err(format!("编码后的图像超过 {MAX_IMAGE_MIB} MiB。"));
        }
        Ok((
            details,
            ToolAttachment {
                mime: mime.to_owned(),
                bytes: encoded,
            },
        ))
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

#[derive(Clone, Copy)]
enum AttachmentEncoding {
    Png,
    Jpeg,
}

impl AttachmentEncoding {
    fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
        }
    }
}

fn decode_image(bytes: &[u8]) -> Result<(DynamicImage, AttachmentEncoding), String> {
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| error.to_string())?;
    let source = reader
        .format()
        .ok_or_else(|| "无法识别图像格式。".to_owned())?;
    let encoding = match source {
        ImageFormat::Png | ImageFormat::Gif => AttachmentEncoding::Png,
        ImageFormat::Jpeg | ImageFormat::WebP => AttachmentEncoding::Jpeg,
        _ => return Err(format!("不支持的图像格式：{source:?}。")),
    };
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
    if source == ImageFormat::WebP {
        image = image.into_rgb8().into();
    }
    Ok((image, encoding))
}
