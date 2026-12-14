use super::Paste;
use agentelier_bridge_connection::{DocumentId, file_input::MAX_BYTES};
use agentelier_ui_chat_session::DraftDocument;
use base64::{Engine, engine::general_purpose::STANDARD};
use bevy::tasks::IoTaskPool;
use std::{fs::File, io::Read, path::Path, sync::Arc};

pub(super) fn prepare(paths: Vec<String>, existing: &[DraftDocument]) -> Result<Paste, String> {
    let mut plain = Vec::new();
    let mut documents = Vec::new();
    let mut total = existing.iter().map(|file| file.bytes).sum::<usize>();
    for path in paths {
        let source = Path::new(&path);
        let Some(mime) = media_type(source) else {
            plain.push(path);
            continue;
        };
        let metadata = source
            .metadata()
            .map_err(|reason| format!("无法访问「{path}」({reason})"))?;
        if !metadata.is_file() {
            plain.push(path);
            continue;
        }
        let filename = source
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_else(|| panic!("Document path has no filename"))
            .to_owned();
        let bytes = metadata.len() as usize;
        if bytes == 0 {
            return Err(format!("「{filename}」是空文件。"));
        }
        if bytes >= MAX_BYTES {
            return Err(format!(
                "「{filename}」须小于 50 MB，可在资源管理器中复制文件路径。"
            ));
        }
        total += bytes;
        if total > MAX_BYTES {
            return Err("草稿附件合计不能超过 50 MB，请分次发送。".to_owned());
        }
        documents.push((
            DraftDocument {
                id: DocumentId::new_v4(),
                path,
                filename,
                bytes,
                data: Arc::default(),
            },
            mime,
        ));
    }
    Ok(Paste::Files {
        paths: plain.join(" "),
        documents: documents
            .into_iter()
            .map(|(document, mime)| {
                load(&document, mime);
                document
            })
            .collect(),
    })
}

fn load(document: &DraftDocument, mime: &'static str) {
    let pending = Arc::downgrade(&document.data);
    let path = document.path.clone();
    let bytes = document.bytes;
    let name = document.filename.clone();
    IoTaskPool::get()
        .spawn(async move {
            if let Some(data) = pending.upgrade() {
                let result = read(&path, bytes, mime).map_err(|reason| {
                    format!("无法读取「{name}」({reason})，请重新粘贴或改为仅路径。")
                });
                assert!(
                    data.set(result).is_ok(),
                    "Document snapshot was already available"
                );
            }
        })
        .detach();
}

fn read(path: &str, expected: usize, mime: &str) -> std::io::Result<Arc<str>> {
    // A file can grow or be replaced after inspecting its clipboard entry.
    let mut input = File::open(path)?.take(expected as u64 + 1);
    let mut bytes = Vec::with_capacity(expected + 1);
    input.read_to_end(&mut bytes)?;
    if bytes.len() != expected {
        return Err(std::io::Error::other("文件大小已改变"));
    }
    // .key can also be a private key.
    if mime == "application/vnd.apple.keynote" && !bytes.starts_with(b"PK\x03\x04") {
        return Err(std::io::Error::other("未识别为 Keynote 文档"));
    }
    let mut url = format!("data:{mime};base64,");
    STANDARD.encode_string(bytes, &mut url);
    Ok(url.into())
}

fn media_type(path: &Path) -> Option<&'static str> {
    Some(
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "pdf" => "application/pdf",
            "doc" | "dot" => "application/msword",
            "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            "odt" => "application/vnd.oasis.opendocument.text",
            "rtf" => "application/rtf",
            "pages" => "application/vnd.apple.pages",
            "key" => "application/vnd.apple.keynote",
            "pot" | "ppa" | "pps" | "ppt" | "pwz" | "wiz" => "application/vnd.ms-powerpoint",
            "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            "xla" | "xlb" | "xlc" | "xlm" | "xls" | "xlt" | "xlw" => "application/vnd.ms-excel",
            "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            "csv" => "text/csv",
            "tsv" => "text/tsv",
            "iif" => "text/x-iif",
            "txt" | "text" => "text/plain",
            "md" | "markdown" => "text/markdown",
            "html" | "htm" => "text/html",
            "json" => "application/json",
            "xml" => "text/xml",
            _ => return None,
        },
    )
}
