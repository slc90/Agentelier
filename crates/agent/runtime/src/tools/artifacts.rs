use super::{ToolDefinition, ToolResult, media_path};
use crate::openai_api::{OpenAiApi, images::ImageOptions};
use agentelier_agent_codex_client::{CodexClient, RequestSource};
use agentelier_agent_session_store::{Artifact, TaskExecution, TaskOrigin, TaskResources};
use agentelier_agent_turns::{ToolDestination, ToolInvocation};
use reqwest::Client;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use url::Url;

pub(super) const LOCAL: &str = "deliver_media";
pub(super) const WEB: &str = "deliver_web_media";
pub(super) const GENERATE: &str = "generate_image";
const DOWNLOAD_IDLE: Duration = Duration::from_secs(30);

pub(super) fn local_definition(lumi_space: &Path) -> ToolDefinition {
    let lumi_space = lumi_space.to_owned();
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": LOCAL, "strict": false,
            "description": "Deliver a local image (JPEG, PNG, WebP, GIF, BMP) or audio file (WAV, MP3, FLAC) to this chat. Insert the returned marker verbatim in its own ordinary Markdown paragraph where the media should appear. Only for images from 表情包, put the marker within ordinary prose for a small inline sticker, or alone in a paragraph for a large sticker. Adjacent inline stickers are allowed.",
            "parameters": {
                "type": "object", "required": ["path"], "additionalProperties": false,
                "properties": {
                    "path": {"type": "string", "description": "Absolute path, path relative to the session working directory, or data/lumi_space/collection/<file> for your personal materials."},
                    "name": {"type": "string", "description": "Optional display name for the delivered media."}
                }
            }
        }),
        run: Arc::new(move |invocation, cancel, destination| {
            let lumi_space = lumi_space.clone();
            Box::pin(async move {
                tokio::task::spawn_blocking(move || {
                    local(invocation, &cancel, &destination, &lumi_space)
                })
                .await
                .unwrap_or_else(|error| panic!("Local media worker failed: {error}"))
            })
        }),
    }
}

pub(super) fn web_definition() -> ToolDefinition {
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": WEB, "strict": false,
            "description": "After using web_search to find suitable images or audio, deliver the selected actual media file by its HTTP(S) download URL. A page containing the media will fail. Insert the returned marker verbatim in its own ordinary Markdown paragraph.",
            "parameters": {
                "type": "object", "required": ["url"], "additionalProperties": false,
                "properties": {
                    "url": {"type": "string", "description": "URL of the selected JPEG, PNG, WebP, GIF, BMP, WAV, MP3, or FLAC file."},
                    "name": {"type": "string", "description": "Optional display name for the delivered media."}
                }
            }
        }),
        run: Arc::new(|invocation, cancel, destination| {
            Box::pin(async move {
                let source = download(&invocation.arguments);
                remote(invocation.task.origin, destination, cancel, source).await
            })
        }),
    }
}

pub(super) fn generation_definition(client: &Arc<CodexClient>) -> ToolDefinition {
    let client = Arc::clone(client);
    let parameters = super::artifact_catalog::parameters::<GenerateArguments>();
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": GENERATE, "strict": false,
            "description": "Generate an original image from a text prompt and deliver it to this chat. Insert the returned marker verbatim in its own ordinary Markdown paragraph. If generation or delivery fails, explain the returned reason.",
            "parameters": parameters
        }),
        run: Arc::new(move |invocation, cancel, destination| {
            let client = Arc::clone(&client);
            Box::pin(async move {
                let turn = invocation.task.origin.turn.to_string();
                let source = generate(&client, destination.source(), &turn, &invocation.arguments);
                remote(invocation.task.origin, destination, cancel, source).await
            })
        }),
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct GenerateArguments {
    #[schemars(description = "Description of the image to generate.")]
    prompt: String,
    #[schemars(description = "Optional display name for the generated image.")]
    name: Option<String>,
    #[schemars(
        description = "Optional generation settings used by the OpenAI Images API. Include the requested visual intent in the prompt for both services."
    )]
    #[serde(default)]
    openai: ImageOptions,
}

async fn generate(
    client: &CodexClient,
    source: RequestSource,
    turn: &str,
    raw: &str,
) -> Result<(Vec<u8>, Option<String>), String> {
    let arguments: GenerateArguments =
        serde_json::from_str(raw).map_err(|error| error.to_string())?;
    if arguments.prompt.trim().is_empty() {
        return Err("图片生成描述不能为空。".to_owned());
    }
    let api = OpenAiApi::new(client)
        .await
        .map_err(|error| error.to_string())?;
    let bytes = match api
        .generate_image(&arguments.prompt, &arguments.openai, turn)
        .await
    {
        Ok(bytes) => bytes,
        Err(error) => {
            let Some(account) = error.fallback_account(source) else {
                return Err(format!("OpenAI 图片生成失败：{error}"));
            };
            tracing::info!(turn, "OpenAI API 余额耗尽，本次文生图回退到原 Codex 账号");
            let bytes = client
                .generate_image(account, turn, &arguments.prompt)
                .await
                .map_err(|error| format!("OpenAI API 余额耗尽，Codex 图片生成回退失败：{error}"))?;
            if !matches!(
                image::guess_format(&bytes),
                Ok(image::ImageFormat::Png | image::ImageFormat::Jpeg)
            ) {
                return Err(
                    "OpenAI API 余额耗尽，Codex 图片生成回退失败：未返回 PNG 或 JPEG 原件。"
                        .to_owned(),
                );
            }
            bytes
        }
    };
    Ok((bytes, arguments.name))
}

async fn remote(
    origin: TaskOrigin,
    destination: ToolDestination,
    cancel: CancellationToken,
    source: impl Future<Output = Result<(Vec<u8>, Option<String>), String>>,
) -> ToolResult {
    let acquired = tokio::select! {
        biased;
        () = cancel.cancelled() => Err("媒体获取已取消。".to_owned()),
        result = source => result,
    };
    let result = match acquired {
        Ok((bytes, name)) => {
            let cancel = cancel.clone();
            tokio::task::spawn_blocking(move || {
                submit(&destination, origin, name, bytes, false, &cancel)
            })
            .await
            .unwrap_or_else(|error| panic!("Remote media worker failed: {error}"))
        }
        Err(error) => Err(error),
    };
    outcome(result, &cancel)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WebArguments {
    url: Url,
    name: Option<String>,
}

async fn download(raw: &str) -> Result<(Vec<u8>, Option<String>), String> {
    let arguments: WebArguments = serde_json::from_str(raw).map_err(|error| error.to_string())?;
    Ok((
        fetch(arguments.url)
            .await?
            .bytes()
            .await
            .map_err(|error| format!("媒体下载中断：{error}"))?
            .to_vec(),
        arguments.name,
    ))
}

pub(super) async fn fetch(url: Url) -> Result<reqwest::Response, String> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err("媒体下载地址必须使用 HTTP 或 HTTPS。".to_owned());
    }
    let client = Client::builder()
        .connect_timeout(DOWNLOAD_IDLE)
        .read_timeout(DOWNLOAD_IDLE)
        .build()
        .map_err(|error| format!("无法初始化下载：{error}"))?;
    client
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| format!("文件下载失败：{error}"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LocalArguments {
    path: PathBuf,
    name: Option<String>,
}

fn local(
    invocation: ToolInvocation,
    cancel: &CancellationToken,
    destination: &ToolDestination,
    lumi_space: &Path,
) -> ToolResult {
    let result = (|| {
        let arguments: LocalArguments =
            serde_json::from_str(&invocation.arguments).map_err(|error| error.to_string())?;
        let path = media_path(
            lumi_space,
            invocation.task.directory.as_deref(),
            &arguments.path,
        )?;
        let sticker = path.starts_with(lumi_space.join(crate::space::COLLECTION).join("表情包"));
        let mut file = File::open(&path).map_err(|error| format!("无法打开媒体文件：{error}"))?;
        if !file
            .metadata()
            .map_err(|error| error.to_string())?
            .is_file()
        {
            return Err("只能交付普通媒体文件。".to_owned());
        }
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)
            .map_err(|error| format!("无法读取媒体文件：{error}"))?;
        submit(
            destination,
            invocation.task.origin,
            arguments.name,
            bytes,
            sticker,
            cancel,
        )
    })();
    outcome(result, cancel)
}

pub(super) fn submit(
    destination: &ToolDestination,
    origin: TaskOrigin,
    name: Option<String>,
    bytes: Vec<u8>,
    sticker: bool,
    cancel: &CancellationToken,
) -> Result<Artifact, String> {
    if cancel.is_cancelled() {
        return Err("媒体交付已取消。".to_owned());
    }
    destination
        .submit_artifact(origin, name, bytes, sticker)
        .map_err(|error| format!("无法交付媒体：{error}"))
}

pub(super) fn outcome(result: Result<Artifact, String>, cancel: &CancellationToken) -> ToolResult {
    let (execution, text) = match result {
        Ok(artifact) => (
            TaskExecution::Succeeded,
            json!({"marker": artifact.marker(), "media": artifact.media, "name": artifact.name}),
        ),
        Err(_) if cancel.is_cancelled() => (
            TaskExecution::Cancelled,
            json!({"error": "媒体交付已取消。"}),
        ),
        Err(error) => (TaskExecution::Failed, json!({"error": error})),
    };
    ToolResult {
        execution,
        resources: TaskResources::None,
        text: text.to_string(),
        attachments: Vec::new(),
    }
}
