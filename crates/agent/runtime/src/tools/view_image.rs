use super::{ToolDefinition, ToolResult, resolve_path};
use agentelier_agent_session_store::{TaskExecution, TaskResources, ToolAttachment};
use agentelier_agent_turns::ToolInvocation;
use image::{
    DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits,
    codecs::{jpeg::JpegEncoder, png::PngEncoder},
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

const MAX_IMAGE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_IMAGE_EDGE: u32 = 4096;
const MAX_DECODE_BYTES: u64 = 128 * 1024 * 1024;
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
        if !metadata.is_file() || metadata.len() > MAX_IMAGE_BYTES {
            return Err("图像须为不超过 8 MiB 的普通文件。".to_owned());
        }
        let mut bytes = Vec::new();
        File::open(path)
            .map_err(|error| error.to_string())?
            .take(MAX_IMAGE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        if bytes.len() as u64 > MAX_IMAGE_BYTES {
            return Err("读取的图像超过 8 MiB。".to_owned());
        }
        let (image, encoding) = catch_unwind(|| decode_image(&bytes))
            .map_err(|_| "解码器拒绝了损坏的图像数据。".to_owned())??;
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
    let mut reader = ImageReader::new(Cursor::new(bytes))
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
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_EDGE);
    limits.max_image_height = Some(MAX_IMAGE_EDGE);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    reader.limits(limits.clone());
    let mut decoder = reader.into_decoder().map_err(|error| error.to_string())?;
    limits
        .reserve(decoder.total_bytes())
        .and_then(|()| decoder.set_limits(limits))
        .map_err(|error| error.to_string())?;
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
