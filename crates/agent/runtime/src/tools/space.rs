use super::{ToolDefinition, ToolResult, artifact_catalog::parameters, artifacts, resolve_path};
use crate::space::{Source, Space, SpaceChange, SpaceQuery};
use agentelier_agent_session_store::{HistoryMessage, TaskExecution, TaskResources};
use agentelier_agent_turns::ToolDestination;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Serialize;
use serde_json::json;
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
    sync::Arc,
};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

pub(super) const SEARCH: &str = "space_search";
pub(super) const CHANGE: &str = "space_change";

pub(super) fn search(space: &Arc<Space>) -> ToolDefinition {
    let space = Arc::clone(space);
    ToolDefinition {
        declaration: json!({
            "type":"function","name":SEARCH,"strict":false,
            "description":"Browse or search your personal collection across chats, including 自画像 (portraits) and 表情包 (stickers). Use returned paths with view_image or deliver_media.",
            "parameters":parameters::<SpaceQuery>()
        }),
        run: Arc::new(move |call, cancel, _| {
            let space = Arc::clone(&space);
            Box::pin(async move {
                run(cancel, move || {
                    space.search(serde_json::from_str(&call.arguments)?)
                })
                .await
            })
        }),
    }
}

pub(super) fn change(space: &Arc<Space>) -> ToolDefinition {
    let space = Arc::clone(space);
    ToolDefinition {
        declaration: json!({
            "type":"function","name":CHANGE,"strict":false,"async":true,
            "description":"Manage one personal file. save copies a source without overwriting. update changes tags/description, moves, or replaces contents. delete removes one file. Sources: local absolute or session-relative file, web direct HTTP(S) file URL, UTF-8 text, artifact marker from this chat, or 1-based user_image number in the latest user message with pictures. Saving does not send a message.",
            "parameters":parameters::<SpaceChange>()
        }),
        run: Arc::new(move |call, cancel, destination| {
            let space = Arc::clone(&space);
            Box::pin(async move {
                let mut change: SpaceChange = match serde_json::from_str(&call.arguments) {
                    Ok(change) => change,
                    Err(error) => return failed(error),
                };
                let source = change.source.take();
                let downloaded = if let Some(Source::Web { url }) = &source {
                    tokio::select! {
                        ()=cancel.cancelled()=>return cancelled(),
                        result=download(url)=>match result{
                            Ok(file)=>Some(file),
                            Err(error)=>return failed(error)
                        }
                    }
                } else {
                    None
                };
                run(cancel, move || {
                    let reader = match source {
                        Some(Source::Web { .. }) => {
                            downloaded.map(|file| Box::new(file) as Box<dyn Read>)
                        }
                        Some(source) => Some(open(
                            source,
                            call.task.directory.as_deref(),
                            Some(&destination),
                        )?),
                        None => None,
                    };
                    let path = space.change(change, reader)?;
                    Ok(json!({"path":path}))
                })
                .await
            })
        }),
    }
}

async fn download(url: &str) -> Result<File, String> {
    let mut response = artifacts::fetch(url.parse().map_err(|_| "下载地址无效。")?).await?;
    let mut file = tokio::fs::File::from_std(tempfile::tempfile().map_err(|e| e.to_string())?);
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        file.write_all(&chunk).await.map_err(|e| e.to_string())?;
    }
    file.rewind().await.map_err(|e| e.to_string())?;
    Ok(file.into_std().await)
}

pub(super) fn open(
    source: Source,
    base: Option<&Path>,
    chat: Option<&ToolDestination>,
) -> io::Result<Box<dyn Read>> {
    let session = || chat.ok_or_else(|| io::Error::other("该来源需要当前聊天。"));
    Ok(match source {
        Source::Local { path } => {
            let path = resolve_path(base, &path)
                .ok_or_else(|| io::Error::other("请提供本地文件的完整路径。"))?;
            Box::new(File::open(path)?)
        }
        Source::Text { text } => Box::new(io::Cursor::new(text.into_bytes())),
        Source::Artifact { marker } => {
            let id = marker
                .strip_prefix("::artifact[")
                .and_then(|s| s.strip_suffix(']'))
                .unwrap_or(&marker);
            Box::new(session()?.open_artifact(id.parse().map_err(io::Error::other)?)?)
        }
        Source::UserImage { number } => {
            let history = session()?.snapshot();
            let image = history
                .turns
                .iter()
                .rev()
                .flat_map(|turn| turn.messages.iter().rev())
                .find_map(|message| match message {
                    HistoryMessage::User(user) if !user.screenshots.is_empty() => {
                        Some(&user.screenshots)
                    }
                    _ => None,
                })
                .and_then(|images| images.get(number.checked_sub(1)?))
                .ok_or_else(|| io::Error::other("没有找到这个编号的用户图片。"))?;
            Box::new(io::Cursor::new(
                STANDARD
                    .decode(image.png_base64.as_bytes())
                    .map_err(io::Error::other)?,
            ))
        }
        Source::Web { .. } => return Err(io::Error::other("网络来源需要异步下载。")),
    })
}

#[cfg(feature = "brp")]
pub(crate) fn local_change(space: &Space, mut change: SpaceChange) -> io::Result<String> {
    let reader = change
        .source
        .take()
        .map(|source| open(source, None, None))
        .transpose()?;
    space.change(change, reader)
}

async fn run<T: Serialize>(
    cancel: CancellationToken,
    operation: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> ToolResult {
    tokio::task::spawn_blocking(move || {
        if cancel.is_cancelled() {
            return cancelled();
        }
        match operation() {
            Ok(value) => result(TaskExecution::Succeeded, value),
            Err(error) => failed(error),
        }
    })
    .await
    .unwrap_or_else(|error| panic!("Personal space worker failed: {error}"))
}

fn cancelled() -> ToolResult {
    result(
        TaskExecution::Cancelled,
        json!({"error":"资料操作已取消。"}),
    )
}

fn failed(error: impl std::fmt::Display) -> ToolResult {
    result(TaskExecution::Failed, json!({"error":error.to_string()}))
}

fn result(execution: TaskExecution, value: impl Serialize) -> ToolResult {
    ToolResult {
        execution,
        text: serde_json::to_string(&value)
            .unwrap_or_else(|error| panic!("Cannot serialize personal space result: {error}")),
        resources: TaskResources::None,
        attachments: Vec::new(),
    }
}
