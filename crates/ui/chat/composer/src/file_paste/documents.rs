use super::Paste;
use agentelier_bridge_connection::{DocumentId, UserAudio, UserDocument, file_input::MAX_BYTES};
use agentelier_ui_chat_session::{DraftFile, DraftFileKind, FileSnapshot};
use base64::{Engine, engine::general_purpose::STANDARD};
use bevy::tasks::IoTaskPool;
use std::{fs::File, io::Read, path::Path, sync::Arc};

pub(super) fn prepare<'a>(
    paths: Vec<String>,
    existing: impl Iterator<Item = &'a DraftFile>,
) -> Result<Paste, String> {
    let mut plain = Vec::new();
    let mut files = Vec::new();
    let mut total = existing.map(|file| file.bytes).sum::<usize>();
    for path in paths {
        let source = Path::new(&path);
        let Some(kind) = classify(source) else {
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
            .unwrap_or_else(|| panic!("Attachment path has no filename"))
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
        files.push(DraftFile {
            id: DocumentId::new_v4(),
            path,
            filename,
            bytes,
            kind,
            data: Arc::default(),
        });
    }
    for file in &files {
        load(file);
    }
    Ok(Paste::Files {
        paths: plain.join(" "),
        files,
    })
}

fn load(document: &DraftFile) {
    let id = document.id;
    let kind = document.kind;
    let pending = Arc::downgrade(&document.data);
    let path = document.path.clone();
    let bytes = document.bytes;
    let name = document.filename.clone();
    IoTaskPool::get()
        .spawn(async move {
            if let Some(data) = pending.upgrade() {
                let result = read(&path, bytes)
                    .and_then(|bytes| match kind {
                        DraftFileKind::Document(mime) => {
                            document_url(bytes, mime).map(|data_url| {
                                FileSnapshot::Document(UserDocument {
                                    id,
                                    filename: name.clone(),
                                    data_url,
                                })
                            })
                        }
                        DraftFileKind::Audio => {
                            UserAudio::snapshot(id, name.clone(), bytes).map(FileSnapshot::Audio)
                        }
                        DraftFileKind::Image => {
                            super::images::snapshot(bytes, id, &name).map(FileSnapshot::Image)
                        }
                    })
                    .map_err(|reason| {
                        format!("无法读取「{name}」({reason})，请重新粘贴或改为仅路径。")
                    });
                assert!(
                    data.set(result).is_ok(),
                    "Attachment snapshot was already available"
                );
            }
        })
        .detach();
}

fn read(path: &str, expected: usize) -> std::io::Result<Vec<u8>> {
    // A file can grow or be replaced after inspecting its clipboard entry.
    let mut input = File::open(path)?.take(expected as u64 + 1);
    let mut bytes = Vec::with_capacity(expected + 1);
    input.read_to_end(&mut bytes)?;
    if bytes.len() != expected {
        return Err(std::io::Error::other("文件大小已改变"));
    }
    Ok(bytes)
}

fn document_url(bytes: Vec<u8>, mime: &str) -> std::io::Result<Arc<str>> {
    // .key can be a private key, and .ts can be an MPEG transport stream.
    if mime == "application/vnd.apple.keynote" && !bytes.starts_with(b"PK\x03\x04") {
        return Err(std::io::Error::other("未识别为 Keynote 文档"));
    }
    if mime == "text/x-typescript" && std::str::from_utf8(&bytes).is_err() {
        return Err(std::io::Error::other("未识别为 TypeScript 文本"));
    }
    let mut url = format!("data:{mime};base64,");
    STANDARD.encode_string(bytes, &mut url);
    Ok(url.into())
}

fn classify(path: &Path) -> Option<DraftFileKind> {
    match path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "png" | "jpg" | "jpeg" | "jfif" | "gif" | "webp" | "bmp" => Some(DraftFileKind::Image),
        "wav" | "mp3" | "flac" => Some(DraftFileKind::Audio),
        _ => media_type(path).map(DraftFileKind::Document),
    }
}

fn media_type(path: &Path) -> Option<&'static str> {
    match path.file_name()?.to_str()?.to_ascii_lowercase().as_str() {
        "makefile" | "gnumakefile" => return Some("text/x-makefile"),
        "dockerfile" => return Some("text/x-dockerfile"),
        "cmakelists.txt" => return Some("text/x-cmake"),
        _ => {}
    }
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
            "txt" | "text" | "log" | "conf" | "def" | "dic" | "in" | "list" | "bat" | "cmd" => {
                "text/plain"
            }
            "md" | "markdown" => "text/markdown",
            "rst" => "text/x-rst",
            "htm" | "html" => "text/html",
            "xml" => "text/xml",
            "json" => "application/json",
            "json5" => "application/json5",
            "jsonl" | "ndjson" => "application/x-ndjson",
            "yaml" | "yml" => "application/yaml",
            "toml" => "application/toml",
            "ini" => "text/x-ini",
            "properties" => "text/x-properties",
            "eml" | "mht" | "mhtml" | "mime" | "nws" => "message/rfc822",
            "ics" | "ifb" => "text/calendar",
            "vcf" => "text/x-vcard",
            "srt" => "application/x-subrip",
            "vtt" => "text/vtt",
            "tex" => "text/x-tex",
            "diff" => "text/x-diff",
            "patch" => "text/x-patch",
            "c" | "h" => "text/x-c",
            "cc" | "cpp" | "cxx" | "hh" | "hpp" | "hxx" => "text/x-c++",
            "asm" | "s" => "text/x-asm",
            "rs" => "text/x-rust",
            "py" | "pyi" => "text/x-python",
            "cs" => "text/x-csharp",
            "go" => "text/x-go",
            "java" => "text/x-java",
            "kt" | "kts" => "text/x-kotlin",
            "swift" => "text/x-swift",
            "js" | "mjs" | "cjs" => "text/javascript",
            "ts" | "mts" | "cts" => "text/x-typescript",
            "jsx" => "text/jsx",
            "tsx" => "text/tsx",
            "css" => "text/css",
            "scss" => "text/x-scss",
            "sass" => "text/x-sass",
            "less" => "text/x-less",
            "sql" => "text/x-sql",
            "graphql" | "gql" => "application/graphql",
            "proto" => "text/x-protobuf",
            "sh" | "ksh" => "text/x-shellscript",
            "bash" => "text/x-bash",
            "zsh" => "text/x-zsh",
            "ps1" | "psm1" => "application/x-powershell",
            "pl" | "pm" => "text/x-perl",
            "php" => "text/x-php",
            "rb" => "text/x-ruby",
            "lua" => "text/x-lua",
            "scala" => "text/x-scala",
            "r" => "text/x-r",
            "jl" => "text/x-julia",
            "dart" => "text/x-dart",
            "hs" => "text/x-haskell",
            "clj" => "text/x-clojure",
            "groovy" => "text/x-groovy",
            "gradle" => "text/x-gradle",
            "cmake" => "text/x-cmake",
            "tf" => "text/x-terraform",
            "hcl" => "text/x-hcl",
            _ => return None,
        },
    )
}
