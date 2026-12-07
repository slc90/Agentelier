use super::{ToolDefinition, ToolResult, resolve_path};
use agentelier_agent_session_store::{TaskExecution, TaskResources, ToolAttachment};
use agentelier_agent_turns::ToolInvocation;
use image::{ImageFormat, ImageReader, Limits};
use serde::Deserialize;
use serde_json::json;
use std::{
    fs::File,
    io::{Cursor, Read},
    path::PathBuf,
    sync::Arc,
};
use tokio_util::sync::CancellationToken;

const MAX_IMAGE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_IMAGE_EDGE: u32 = 4096;
const MAX_DECODE_BYTES: u64 = 128 * 1024 * 1024;

pub(super) fn definition() -> ToolDefinition {
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": "view_image", "async": true, "strict": false,
            "description": "Read a local PNG or JPEG image into the model context.",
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
        let format = image::guess_format(&bytes).map_err(|error| error.to_string())?;
        let mut limits = Limits::default();
        limits.max_image_width = Some(MAX_IMAGE_EDGE);
        limits.max_image_height = Some(MAX_IMAGE_EDGE);
        limits.max_alloc = Some(MAX_DECODE_BYTES);
        let mime = match format {
            ImageFormat::Png => {
                let decoder = image::codecs::png::PngDecoder::with_limits(
                    Cursor::new(&bytes),
                    limits.clone(),
                )
                .map_err(|error| error.to_string())?;
                if decoder.is_apng().map_err(|error| error.to_string())? {
                    return Err("图像工具只支持静态 PNG 与 JPEG。".to_owned());
                }
                "image/png"
            }
            ImageFormat::Jpeg => "image/jpeg",
            _ => return Err("图像工具只支持静态 PNG 与 JPEG。".to_owned()),
        };
        let mut reader = ImageReader::with_format(Cursor::new(&bytes), format);
        reader.limits(limits);
        let image = reader.decode().map_err(|error| error.to_string())?;
        let details = json!({"width": image.width(), "height": image.height(), "mime": mime});
        Ok((
            details,
            ToolAttachment {
                mime: mime.to_owned(),
                bytes,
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
