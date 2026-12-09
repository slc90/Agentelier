use super::{ToolDefinition, ToolResult, resolve_path};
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
                let downloaded = tokio::select! {
                    biased;
                    () = cancel.cancelled() => Err("下载已取消。".to_owned()),
                    result = download(&invocation.arguments) => result,
                };
                let result = match downloaded {
                    Ok((bytes, name)) => {
                        let cancel = cancel.clone();
                        tokio::task::spawn_blocking(move || {
                            submit(&destination, invocation.task.origin, name, bytes, &cancel)
                        })
                        .await
                        .unwrap_or_else(|error| panic!("Downloaded media worker failed: {error}"))
                    }
                    Err(error) => Err(error),
                };
                outcome(result, &cancel)
            })
        }),
    }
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

fn outcome(result: Result<Artifact, String>, cancel: &CancellationToken) -> ToolResult {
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
