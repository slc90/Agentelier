use super::{CodexClient, ToolDefinition, ToolResult, resolve_path};
use agentelier_agent_codex_client::RequestSource;
use agentelier_agent_session_store::{TaskExecution, TaskResources};
use serde::Deserialize;
use serde_json::json;
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::io::AsyncReadExt;

const MAX_UPLOAD: u64 = 128 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_mins(3);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    path: PathBuf,
    question: Option<String>,
}

pub(super) fn upload(client: &Arc<CodexClient>) -> ToolDefinition {
    let client = Arc::clone(client);
    ToolDefinition {
        declaration: json!({
            "type":"function","name":"open_video","strict":false,
            "description":"Analyze a local MP4 or WebM (up to 128 MiB) with native video_read. Only upload to OpenAI when the user requests video analysis. Bundle questions into one request.",
            "parameters":{"type":"object","required":["path"],"additionalProperties":false,
                "properties":{
                    "path":{"type":"string","description":"Absolute path or path relative to the session directory."},
                    "question":{"type":"string","description":"What to observe or transcribe, including time ranges."}
                }
            }
        }),
        run: Arc::new(move |invocation, cancel, destination| {
            let client = Arc::clone(&client);
            Box::pin(async move {
                let read = async {
                    if !destination
                        .request_tools()
                        .items
                        .iter()
                        .any(|t| t["name"] == "open_video")
                    {
                        return Err("当前会话未启用视频分析".to_owned());
                    }
                    let args: Arguments =
                        serde_json::from_str(&invocation.arguments).map_err(|e| e.to_string())?;
                    let path = resolve_path(invocation.task.directory.as_deref(), &args.path)
                        .ok_or("需要绝对路径或会话工作目录")?;
                    let metadata = tokio::fs::metadata(&path)
                        .await
                        .map_err(|e| e.to_string())?;
                    if !metadata.is_file() {
                        return Err("需要本地普通文件".to_owned());
                    }

                    if !matches!(destination.source(), RequestSource::Api) {
                        return Err("只有 API 会话支持视频上传".to_owned());
                    }
                    let ext = path
                        .extension()
                        .and_then(|s| s.to_str())
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    if !matches!(ext.as_str(), "mp4" | "webm") || metadata.len() > MAX_UPLOAD {
                        return Err("仅支持不超过 128 MiB 的 MP4 或 WebM 文件".to_owned());
                    }
                    let mut bytes = Vec::new();
                    tokio::fs::File::open(&path)
                        .await
                        .map_err(|e| e.to_string())?
                        .take(MAX_UPLOAD + 1)
                        .read_to_end(&mut bytes)
                        .await
                        .map_err(|e| e.to_string())?;
                    if bytes.len() as u64 > MAX_UPLOAD {
                        return Err("视频超过 128 MiB".to_owned());
                    }
                    let question = args.question.as_deref().unwrap_or(
                        "Describe the visuals, actions and sounds with timestamps. Transcribe speech.",
                    );
                    let analysis = client.analyze_video(bytes, &ext, question).await?;
                    Ok(analysis)
                };
                let (execution, details) = tokio::select! {
                    _=cancel.cancelled()=>(TaskExecution::Cancelled,json!({"error":"视频分析已取消"})),
                    result=tokio::time::timeout(TIMEOUT,read)=>match result{
                        Ok(Ok(details))=>(TaskExecution::Succeeded,details),
                        Ok(Err(reason))=>(TaskExecution::Failed,json!({"error":reason})),
                        Err(_)=>(TaskExecution::Failed,json!({"error":"视频分析超时"}))
                    }
                };
                ToolResult {
                    execution,
                    resources: TaskResources::None,
                    text: details.to_string(),
                    attachments: vec![],
                }
            })
        }),
    }
}
