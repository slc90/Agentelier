use super::{ToolDefinition, ToolResult, resolve_path};
use crate::{
    api_config::ApiConfig,
    openai_api::{ApiRoute, OpenAiApi, images::ImageOptions},
};
use agentelier_agent_codex_client::CodexClient;
use agentelier_agent_session_store::{Artifact, TaskExecution, TaskOrigin, TaskResources};
use agentelier_agent_turns::{ToolDestination, ToolInvocation};
use reqwest::Client;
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

pub(super) fn local_definition(gpt_space: &Path) -> ToolDefinition {
    let gpt_space = gpt_space.to_owned();
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": LOCAL, "async": true, "strict": false,
            "description": "Deliver a local image (JPEG, PNG, WebP, GIF, BMP) or audio file (WAV, MP3, FLAC) to this chat. Insert the returned marker verbatim in its own ordinary Markdown paragraph where the media should appear.",
            "parameters": {
                "type": "object", "required": ["path"], "additionalProperties": false,
                "properties": {
                    "path": {"type": "string", "description": "Absolute path, path relative to the session working directory, or data/gpt_space/<file> for your personal materials."},
                    "name": {"type": "string", "description": "Optional display name for the delivered media."}
                }
            }
        }),
        run: Arc::new(move |invocation, cancel, destination| {
            let gpt_space = gpt_space.clone();
            Box::pin(async move {
                tokio::task::spawn_blocking(move || {
                    local(invocation, &cancel, &destination, &gpt_space)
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
            "type": "function", "name": WEB, "async": true, "strict": false,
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

pub(super) fn generation_definition(
    client: &Arc<CodexClient>,
    api_config: &Arc<ApiConfig>,
) -> ToolDefinition {
    let client = Arc::clone(client);
    let api_config = Arc::clone(api_config);
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": GENERATE, "async": true, "strict": false,
            "description": "Generate an original image from a text prompt and deliver it to this chat. Insert the returned marker verbatim in its own ordinary Markdown paragraph. If generation or delivery fails, explain the returned reason.",
            "parameters": {
                "type": "object", "required": ["prompt"], "additionalProperties": false,
                "properties": {
                    "prompt": {"type": "string", "description": "Description of the image to generate."},
                    "name": {"type": "string", "description": "Optional display name for the generated image."},
                    "openai": {
                        "type": "object", "additionalProperties": false,
                        "description": "Optional generation settings used by OpenAI Images API when enabled. Include the requested visual intent in the prompt for both services.",
                        "properties": {
                            "model": {"type": "string", "enum": ["gpt-image-2", "gpt-image-2.5-sunburst", "gpt-image-2.5-flare", "gpt-image-2.6-sunburst", "gpt-image-2.6-flare"]},
                            "size": {"type": "string", "description": "auto (default) or WIDTHxHEIGHT, for example 1536x1024."},
                            "quality": {"type": "string", "enum": ["auto", "low", "medium", "high", "xhigh", "max"]},
                            "background": {"type": "string", "enum": ["auto", "opaque", "transparent"]},
                            "output_format": {"type": "string", "enum": ["png", "jpeg"]}
                        }
                    }
                }
            }
        }),
        run: Arc::new(move |invocation, cancel, destination| {
            let client = Arc::clone(&client);
            let api_config = Arc::clone(&api_config);
            Box::pin(async move {
                let turn = invocation.task.origin.turn.to_string();
                let source = generate(
                    &client,
                    &api_config,
                    destination.account(),
                    &turn,
                    &invocation.arguments,
                );
                remote(invocation.task.origin, destination, cancel, source).await
            })
        }),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GenerateArguments {
    prompt: String,
    name: Option<String>,
    #[serde(default)]
    openai: ImageOptions,
}

async fn generate(
    client: &CodexClient,
    api_config: &ApiConfig,
    account: agentelier_agent_codex_client::AccountBinding,
    turn: &str,
    raw: &str,
) -> Result<(Vec<u8>, Option<String>), String> {
    let arguments: GenerateArguments =
        serde_json::from_str(raw).map_err(|error| error.to_string())?;
    if arguments.prompt.trim().is_empty() {
        return Err("图片生成描述不能为空。".to_owned());
    }
    let route = OpenAiApi::route(api_config)
        .await
        .map_err(|error| error.to_string())?;
    let bytes = match route {
        ApiRoute::Disabled => codex_image(client, account, turn, &arguments.prompt).await?,
        ApiRoute::OpenAi { version, api } => {
            match api
                .generate_image(&arguments.prompt, &arguments.openai, turn)
                .await
            {
                Ok(bytes) => bytes,
                Err(error) if error.code() == Some("credit_balance_exhausted") => {
                    tracing::info!(
                        turn,
                        version,
                        code = "credit_balance_exhausted",
                        "OpenAI 文生图额度耗尽，原轮次改用 Codex"
                    );
                    api_config.exhaust(version);
                    codex_image(client, account, turn, &arguments.prompt)
                        .await
                        .map_err(|error| format!("余额耗尽，回退失败：{error}"))?
                }
                Err(error) => return Err(format!("OpenAI 图片生成失败：{error}")),
            }
        }
    };
    if !matches!(
        image::guess_format(&bytes),
        Ok(image::ImageFormat::Png | image::ImageFormat::Jpeg)
    ) {
        return Err("图片生成服务未返回 PNG 或 JPEG 原件。".to_owned());
    }
    Ok((bytes, arguments.name))
}

async fn codex_image(
    client: &CodexClient,
    account: agentelier_agent_codex_client::AccountBinding,
    turn: &str,
    prompt: &str,
) -> Result<Vec<u8>, String> {
    tracing::info!(turn, "通过 Codex 生成图片");
    client
        .generate_image(account, turn, prompt)
        .await
        .map_err(|error| format!("Codex 图片生成失败：{error}"))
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
            tokio::task::spawn_blocking(move || submit(&destination, origin, name, bytes, &cancel))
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
    if !matches!(arguments.url.scheme(), "http" | "https") {
        return Err("媒体下载地址必须使用 HTTP 或 HTTPS。".to_owned());
    }
    let client = Client::builder()
        .connect_timeout(DOWNLOAD_IDLE)
        .read_timeout(DOWNLOAD_IDLE)
        .build()
        .map_err(|error| format!("无法初始化下载：{error}"))?;
    let bytes = client
        .get(arguments.url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| format!("媒体下载失败：{error}"))?
        .bytes()
        .await
        .map_err(|error| format!("媒体下载中断：{error}"))?;
    Ok((bytes.to_vec(), arguments.name))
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
    gpt_space: &Path,
) -> ToolResult {
    let result = (|| {
        let arguments: LocalArguments =
            serde_json::from_str(&invocation.arguments).map_err(|error| error.to_string())?;
        let path = if let Ok(relative) = arguments.path.strip_prefix("data/gpt_space") {
            gpt_space.join(relative)
        } else {
            resolve_path(invocation.task.directory.as_deref(), &arguments.path).ok_or(
                "媒体路径必须是绝对路径、相对于会话工作目录的路径或 data/gpt_space/ 下的资料路径。",
            )?
        };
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
            cancel,
        )
    })();
    outcome(result, cancel)
}

fn submit(
    destination: &ToolDestination,
    origin: TaskOrigin,
    name: Option<String>,
    bytes: Vec<u8>,
    cancel: &CancellationToken,
) -> Result<Artifact, String> {
    if cancel.is_cancelled() {
        return Err("媒体交付已取消。".to_owned());
    }
    destination
        .submit_artifact(origin, name, bytes)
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
