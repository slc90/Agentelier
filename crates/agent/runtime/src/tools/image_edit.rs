use super::{ToolDefinition, ToolResult, artifacts::outcome};
use crate::{
    image_edits::{ImageEditOperation, ImageEdits, TOOL, paint_comments, paint_markup},
    openai_api::{ApiRoute, OpenAiApi, images::EditImage},
    reference_image::{ReferenceImage, data_url},
};
use agentelier_agent_codex_client::CodexClient;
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
    let acquire = async {
        let (reference, markup, prompt) = tokio::task::spawn_blocking(move || {
            let reference = ReferenceImage::read(&store, &source)?;
            if !reference.direct && !matches!(operation, ImageEditOperation::Text) {
                return Err("原件格式只支持文字编辑。".into());
            }
            let (width, height) = reference.size;
            let (markup, prompt) = match operation {
                ImageEditOperation::Text => (None, request.prompt),
                ImageEditOperation::Markup { strokes } => {
                    let prompt = format!(
                        "根据独立标注层定位修改区域。最终成图请移除标注笔画。\n{}",
                        request.prompt
                    );
                    (
                        Some(png_data_url(paint_markup(width, height, &strokes))?),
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
                        Some(png_data_url(paint_comments(width, height, &comments))?),
                        prompt,
                    )
                }
            };
            Ok::<_, String>((reference, markup, prompt))
        })
        .await
        .unwrap_or_else(|error| panic!("Image reference task failed: {error}"))?;
        let route = OpenAiApi::route(&edits.api_config)
            .await
            .map_err(|error| error.to_string())?;
        match route {
            ApiRoute::Disabled => {
                if markup.is_some() {
                    return Err("使用图片位置工具需要开启 OpenAI API。".into());
                }
                tracing::info!(turn, "通过 Codex 编辑图片");
                let bytes = client
                    .edit_image(destination.account(), &turn, &prompt, &reference.data_url())
                    .await
                    .map_err(|error| format!("Codex 图片编辑失败：{error}"))?;
                if !matches!(
                    image::guess_format(&bytes),
                    Ok(image::ImageFormat::Png
                        | image::ImageFormat::Jpeg
                        | image::ImageFormat::WebP)
                ) {
                    return Err("Codex 编辑服务未返回受支持的图片原件。".into());
                }
                Ok(bytes)
            }
            ApiRoute::OpenAi { api, .. } => api
                .edit_image(
                    EditImage {
                        prompt: &prompt,
                        reference: &reference.data_url(),
                        markup,
                    },
                    &turn,
                )
                .await
                .map_err(|error| format!("OpenAI 图片编辑失败：{error}")),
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
