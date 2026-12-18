use super::journal::Entry;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::value::RawValue;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    ops::Deref,
    sync::{Arc, Mutex, OnceLock},
};

#[derive(Clone, Deserialize)]
#[serde(from = "String")]
pub struct StoredText(Arc<Source>);

impl std::fmt::Debug for StoredText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("StoredText(..)")
    }
}

enum Source {
    Inline(String),
    ReplayedTool {
        original: StoredText,
        visible: OnceLock<Option<String>>,
    },
    Journal {
        file: Arc<Mutex<File>>,
        offset: u64,
        length: usize,
        value: OnceLock<String>,
    },
}

impl From<String> for StoredText {
    fn from(text: String) -> Self {
        Self(Arc::new(Source::Inline(text)))
    }
}

impl StoredText {
    fn replayed_tool(self) -> Self {
        Self(Arc::new(Source::ReplayedTool {
            original: self,
            visible: OnceLock::new(),
        }))
    }

    pub(super) fn deserialize_tool<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Self, D::Error> {
        Self::deserialize(deserializer).map(Self::replayed_tool)
    }

    // Distinct historical results must still validate as a conflict even if both mask identically.
    fn original(&self) -> &str {
        match self.0.as_ref() {
            Source::ReplayedTool { original, .. } => original.as_str(),
            _ => self.as_str(),
        }
    }

    pub fn as_str(&self) -> &str {
        match self.0.as_ref() {
            Source::Inline(text) => text,
            Source::ReplayedTool { original, visible } => visible
                .get_or_init(|| crate::tool_redaction::redacted(original))
                .as_deref()
                .unwrap_or_else(|| original.as_str()),
            Source::Journal {
                file,
                offset,
                length,
                value,
            } => value.get_or_init(|| {
                let mut bytes = vec![0; *length];
                {
                    let mut reader = file
                        .lock()
                        .unwrap_or_else(|_| panic!("Journal payload lock poisoned"));
                    reader
                        .seek(SeekFrom::Start(*offset))
                        .and_then(|_| reader.read_exact(&mut bytes))
                        .unwrap_or_else(|e| panic!("Cannot read journal payload at {offset}: {e}"));
                }
                serde_json::from_slice(&bytes)
                    .unwrap_or_else(|e| panic!("Invalid journal text at {offset}: {e}"))
            }),
        }
    }
}

impl Deref for StoredText {
    type Target = str;
    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl PartialEq for StoredText {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.original() == other.original()
    }
}
impl Eq for StoredText {}

impl Serialize for StoredText {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

#[derive(Deserialize)]
struct Saved<'a> {
    #[serde(borrow)]
    result: ResultFields<'a>,
}

#[derive(Deserialize)]
struct ResultFields<'a> {
    #[serde(borrow)]
    text: &'a RawValue,
}

#[derive(Deserialize)]
struct Accepted<'a> {
    #[serde(borrow)]
    message: MessageFields<'a>,
}

#[derive(Deserialize)]
struct MessageFields<'a> {
    #[serde(default, borrow)]
    screenshots: Vec<ImageFields<'a>>,
}

#[derive(Deserialize)]
struct ImageFields<'a> {
    #[serde(borrow)]
    png_base64: &'a RawValue,
}

// Use an independent cursor: reading a prior result during conflict checks must not move replay.
pub(super) type PayloadFile = Arc<Mutex<File>>;

pub(super) fn decode(bytes: &[u8], offset: u64, file: &PayloadFile) -> serde_json::Result<Entry> {
    // Short bodies cost less to retain than a later seek. Noncanonical JSON still uses normal replay.
    const MIN_DEFERRED_BYTES: usize = 4096;
    if bytes.len() < MIN_DEFERRED_BYTES {
        return serde_json::from_slice(bytes);
    }
    let fields = if bytes.starts_with(br#"{"type":"tool_result_saved","#) {
        vec![serde_json::from_slice::<Saved<'_>>(bytes)?.result.text]
    } else if bytes.starts_with(br#"{"type":"user_accepted","#) {
        serde_json::from_slice::<Accepted<'_>>(bytes)?
            .message
            .screenshots
            .into_iter()
            .map(|image| image.png_base64)
            .collect()
    } else {
        return serde_json::from_slice(bytes);
    };
    let mut header = Vec::new();
    let mut deferred = Vec::new();
    let mut cursor = 0;
    for (index, field) in fields.into_iter().enumerate() {
        let raw = field.get();
        if !raw.starts_with('"') || raw.len() < MIN_DEFERRED_BYTES {
            continue;
        }
        let start = raw.as_ptr() as usize - bytes.as_ptr() as usize;
        header.extend_from_slice(&bytes[cursor..start]);
        header.extend_from_slice(b"\"\"");
        cursor = start + raw.len();
        let text = StoredText(Arc::new(Source::Journal {
            file: Arc::clone(file),
            offset: offset + start as u64,
            length: raw.len(),
            value: OnceLock::new(),
        }));
        deferred.push((index, text));
    }
    if deferred.is_empty() {
        return serde_json::from_slice(bytes);
    }
    header.extend_from_slice(&bytes[cursor..]);
    let mut entry = serde_json::from_slice(&header)?;
    for (index, text) in deferred {
        match &mut entry {
            Entry::ToolResultSaved { result, .. } => {
                Arc::make_mut(result).text = text.replayed_tool()
            }
            Entry::UserAccepted { message, .. } => message.screenshots[index].png_base64 = text,
            _ => unreachable!("Unexpected journal payload entry"),
        }
    }
    Ok(entry)
}
