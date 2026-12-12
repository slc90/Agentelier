use super::{ToolDefinition, ToolResult, artifacts::outcome};
use crate::{
    image_edits::{ImageEditOperation, ImageEdits, TOOL, paint_comments, paint_markup, paint_mask},
    openai_api::{
        ApiRoute, OpenAiApi,
        images::{EditGuide, EditImage},
    },
    reference_image::{ReferenceImage, data_url},
};
use agentelier_agent_codex_client::{CodexClient, RequestSource};
use agentelier_agent_session_store::MessageId;
use agentelier_agent_turns::{ToolDestination, ToolInvocation};
use serde::Deserialize;
use serde_json::json;
use std::{io::Cursor, sync::Arc};
use tokio_util::sync::CancellationToken;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    request_id: MessageId,
}

pub(super) fn definition(edits: &Arc<ImageEdits>, client: &Arc<CodexClient>) -> ToolDefinition {
    let edits = Arc::clone(edits);
    let client = Arc::clone(client);
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": TOOL, "async": true, "strict": false,
            "description": "Execute a pending edit submitted for a saved image in the current turn. Use the supplied request ID once and include the resulting artifact marker verbatim in its own ordinary Markdown paragraph.",
            "parameters": {"type": "object", "required": ["request_id"], "additionalProperties": false,
                "properties": {"request_id": {"type": "string", "description": "Image edit request ID supplied for this user message."}}}
        }),
        run: Arc::new(move |invocation, cancel, destination| {
            let edits = Arc::clone(&edits);
            let client = Arc::clone(&client);
            Box::pin(async move { run(edits, client, invocation, cancel, destination).await })
        }),
    }
}

async fn run(
    edits: Arc<ImageEdits>,
    client: Arc<CodexClient>,
    invocation: ToolInvocation,
    cancel: CancellationToken,
    destination: ToolDestination,
) -> ToolResult {
    let arguments: Arguments = match serde_json::from_str(&invocation.arguments) {
        Ok(args) => args,
        Err(error) => return outcome(Err(error.to_string()), &cancel),
    };
    let origin = invocation.task.origin;
    let request = match edits.begin(arguments.request_id, &destination.snapshot(), origin.turn) {
        Ok(request) => request,
        Err(reason) => return outcome(Err(reason), &cancel),
    };
    let turn = origin.turn.to_string();
    let store = Arc::clone(&edits.store);
    let source = request.source;
    let operation = request.operation;
    let requires_api = !matches!(operation, ImageEditOperation::Text);
    let acquire = async {
        let transparent = matches!(operation, ImageEditOperation::RemoveBackground);
        let size = match operation {
            ImageEditOperation::Reframe { ratio } => Some(ratio.size()),
            _ => None,
        };
        let (reference, guide, prompt) = tokio::task::spawn_blocking(move || {
            let reference = ReferenceImage::read(
                &store,
                &source,
                matches!(operation, ImageEditOperation::Erase { .. }),
            )?;
            if !reference.direct && !matches!(operation, ImageEditOperation::Text) {
                return Err("原件格式只支持文字编辑。".into());
            }
            let (width, height) = reference.size;
            let (guide, prompt) = match operation {
                ImageEditOperation::Text => (None, request.prompt),
                ImageEditOperation::Reframe { ratio } => (
                    None,
                    format!("根据 {} 的目标宽高比重新安排画面。保留原图主体及视觉风格，按需要重构取景与背景。", ratio.label()),
                ),
                ImageEditOperation::RemoveBackground => (
                    None,
                    "移除所有背景，保留主体完整、原本的位置和边缘细节。将背景像素设为透明。".into(),
                ),
                ImageEditOperation::Markup { strokes, colors, labels } => {
                    use std::fmt::Write as _;
                    let mut prompt = format!(
                        "根据独立标注层定位修改区域。最终成图请移除标注笔画。\n{}",
                        request.prompt
                    );
                    let mut guide = paint_markup(width, height, &strokes, &colors);
                    if !labels.is_empty() {
                        image::imageops::overlay(&mut guide, &paint_comments(width, height, &labels), 0, 0);
                        prompt.push_str("\n标注层中的编号和对应文字：\n");
                        for (index, label) in labels.iter().enumerate() {
                            writeln!(prompt, "{}. {}", index + 1, label.text)
                                .unwrap_or_else(|error| panic!("Cannot format image label: {error}"));
                        }
                    }
                    (Some(EditGuide::Markup(png_data_url(guide)?)), prompt)
                }
                ImageEditOperation::Erase { strokes, brush_widths } => {
                    let prompt = format!(
                        "仅擦除蒙版中透明区域里的物体，按周围内容补齐并保留其余画面。\n{}",
                        request.prompt
                    );
                    (
                        Some(EditGuide::Mask(png_data_url(paint_mask(
                            width, height, &strokes, &brush_widths,
                        ))?)),
                        prompt,
                    )
                }
                ImageEditOperation::Comments { comments } => {
                    use std::fmt::Write as _;
                    let mut prompt = format!(
                        "根据独立标注层的编号对应位置修改，成图请移除标注。\n{}\n",
                        request.prompt
                    );
                    for (index, comment) in comments.iter().enumerate() {
                        writeln!(prompt, "{}. {}", index + 1, comment.text)
                            .unwrap_or_else(|error| panic!("Cannot format image comment: {error}"));
                    }
                    (
                        Some(EditGuide::Markup(png_data_url(paint_comments(
                            width, height, &comments,
                        ))?)),
                        prompt,
                    )
                }
            };
            Ok::<_, String>((reference, guide, prompt))
        })
        .await
        .unwrap_or_else(|error| panic!("Image reference task failed: {error}"))?;
        let route = if requires_api {
            OpenAiApi::new(&edits.api_config.snapshot())
                .await
                .map(ApiRoute::OpenAi)
        } else {
            OpenAiApi::route(&edits.api_config).await
        }
        .map_err(|error| error.to_string())?;
        let reference = reference.data_url();
        let codex_edit = async |account| {
            let bytes = client
                .edit_image(account, &turn, &prompt, &reference)
                .await
                .map_err(|error| format!("Codex 图片编辑失败：{error}"))?;
            if !matches!(
                image::guess_format(&bytes),
                Ok(image::ImageFormat::Png | image::ImageFormat::Jpeg | image::ImageFormat::WebP)
            ) {
                return Err("Codex 编辑服务未返回受支持的图片原件。".to_owned());
            }
            Ok(bytes)
        };
        let api = match route {
            ApiRoute::Disabled => {
                let RequestSource::Codex(account) = destination.source() else {
                    return Err("OpenAI API 图片服务未开启。".into());
                };
                tracing::info!(turn, "通过 Codex 编辑图片");
                return codex_edit(account).await;
            }
            ApiRoute::OpenAi(api) => api,
        };
        let result = api
            .edit_image(
                EditImage {
                    prompt: &prompt,
                    reference: &reference,
                    guide,
                    transparent,
                    size,
                },
                &turn,
            )
            .await;
        match result {
            Ok(bytes) => Ok(bytes),
            Err(error) => {
                if !requires_api && let Some(account) = error.fallback_account(destination.source())
                {
                    tracing::info!(
                        turn,
                        "OpenAI API 余额耗尽，本次文字修图携带原参考图回退到 Codex"
                    );
                    return codex_edit(account)
                        .await
                        .map_err(|reason| format!("OpenAI API 余额耗尽，回退失败：{reason}"));
                }
                Err(format!("OpenAI 图片编辑失败：{error}"))
            }
        }
    };
    let bytes = tokio::select! {
        biased;
        () = cancel.cancelled() => Err("图片编辑已取消。".into()),
        bytes = acquire => bytes,
    };
    let result = match bytes {
        Ok(bytes) => {
            let cancel = cancel.clone();
            tokio::task::spawn_blocking(move || {
                if cancel.is_cancelled() {
                    return Err("图片编辑已取消。".into());
                }
                destination
                    .submit_artifact(origin, None, bytes)
                    .map_err(|error| format!("无法保存编辑结果：{error}"))
            })
            .await
            .unwrap_or_else(|error| panic!("Edited image delivery failed: {error}"))
        }
        Err(error) => Err(error),
    };
    edits.finish(
        arguments.request_id,
        result
            .as_ref()
            .map(|artifact| artifact.id)
            .map_err(Clone::clone),
    );
    outcome(result, &cancel)
}

fn png_data_url(canvas: image::RgbaImage) -> Result<String, String> {
    let mut bytes = Cursor::new(Vec::new());
    canvas
        .write_to(&mut bytes, image::ImageFormat::Png)
        .map_err(|error| format!("无法编码图片选区：{error}"))?;
    Ok(data_url("image/png", bytes.get_ref()))
}
