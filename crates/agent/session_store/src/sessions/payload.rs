use super::journal::Entry;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::value::RawValue;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    ops::Deref,
    sync::{Arc, Mutex, OnceLock},
};

#[derive(Clone, Debug, Deserialize)]
#[serde(from = "String")]
pub struct StoredText(Arc<Source>);

#[derive(Debug)]
enum Source {
    Inline(String),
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
    pub fn as_str(&self) -> &str {
        match self.0.as_ref() {
            Source::Inline(text) => text,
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
        Arc::ptr_eq(&self.0, &other.0) || self.as_str() == other.as_str()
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

// Use an independent cursor: reading a prior result during conflict checks must not move replay.
pub(super) type PayloadFile = Arc<Mutex<File>>;

pub(super) fn decode(bytes: &[u8], offset: u64, file: &PayloadFile) -> serde_json::Result<Entry> {
    // Short bodies cost less to retain than a later seek. Noncanonical JSON still uses normal replay.
    const MIN_DEFERRED_BYTES: usize = 4096;
    if bytes.len() < MIN_DEFERRED_BYTES || !bytes.starts_with(br#"{"type":"tool_result_saved","#) {
        return serde_json::from_slice(bytes);
    }
    let raw = serde_json::from_slice::<Saved<'_>>(bytes)?
        .result
        .text
        .get();
    if !raw.starts_with('"') || raw.len() < MIN_DEFERRED_BYTES {
        return serde_json::from_slice(bytes);
    }
    let start = raw.as_ptr() as usize - bytes.as_ptr() as usize;
    let mut header = Vec::with_capacity(bytes.len() - raw.len() + 2);
    header.extend_from_slice(&bytes[..start]);
    header.extend_from_slice(b"\"\"");
    header.extend_from_slice(&bytes[start + raw.len()..]);
    let mut entry = serde_json::from_slice(&header)?;
    let Entry::ToolResultSaved { result, .. } = &mut entry else {
        unreachable!("Unexpected saved tool entry")
    };
    Arc::make_mut(result).text = StoredText(Arc::new(Source::Journal {
        file: Arc::clone(file),
        offset: offset + start as u64,
        length: raw.len(),
        value: OnceLock::new(),
    }));
    Ok(entry)
}
