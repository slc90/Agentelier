use std::{
    fs::{self, File, ReadDir},
    io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use agentelier_agent_records::temporary_record;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

mod files;

const LEASE_NAME: &str = "lease.json";
const RENEW_MS: u64 = 3_000;
const TTL_MS: u64 = 12_000;
const MAX_SCAN: usize = 128;
const MAX_CLEANUP: usize = 512;
const MAX_IDENTIFIER: usize = 64;
const MAX_TEXT: usize = 1000;
const TIME_DIGITS: usize = 13;
const HEX_DIGITS: usize = 32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    #[default]
    Local,
    Context,
    Normal,
    Urgent,
}

#[derive(Clone, Debug, Serialize)]
pub struct Event {
    pub at_ms: u64,
    pub kind: String,
    pub text: String,
    pub delivery: Delivery,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Payload {
    kind: String,
    text: String,
    // Missing routing information must never opt an older producer into model requests.
    #[serde(default, deserialize_with = "crate::string_tag")]
    delivery: Delivery,
}

#[derive(Serialize, Deserialize)]
struct Lease {
    ticket: String,
    expires_ms: u64,
}

pub struct Inbox {
    source: files::Source,
    ticket: String,
    directory: PathBuf,
    pin: Option<File>,
    scan: Option<ReadDir>,
    started_ms: u64,
    renewed_ms: u64,
}

impl Inbox {
    pub fn open(source: &str) -> io::Result<Self> {
        if !identifier(source) || reserved(source) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "事件源名称无效",
            ));
        }
        let source = files::Source::acquire(source)?;
        let started_ms = timestamp()?;
        if lease(&source.path)?.is_some_and(|lease| lease.expires_ms > started_ms) {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "事件源已有有效租约",
            ));
        }
        let ticket = Uuid::new_v4().simple().to_string();
        let directory = source.path.join(&ticket);
        fs::create_dir(&directory)?;
        let pin = match files::pin(&directory) {
            Ok(pin) => pin,
            Err(error) => {
                drop(fs::remove_dir(&directory));
                return Err(error);
            }
        };
        let inbox = Self {
            source,
            ticket,
            directory,
            pin: Some(pin),
            scan: None,
            started_ms,
            renewed_ms: started_ms,
        };
        inbox.publish(started_ms)?;
        Ok(inbox)
    }

    fn publish(&self, now: u64) -> io::Result<()> {
        let lease = Lease {
            ticket: self.ticket.clone(),
            expires_ms: now.saturating_add(TTL_MS),
        };
        temporary_record(&self.source.path, &lease)?
            .persist(self.source.path.join(LEASE_NAME))
            .map_err(|error| error.error)?;
        Ok(())
    }

    pub fn poll(&mut self) -> io::Result<Vec<Event>> {
        let now = timestamp()?;
        if lease(&self.source.path)?.is_none_or(|lease| lease.ticket != self.ticket) {
            return Err(io::Error::other("当前信箱不再持有事件源租约"));
        }
        if now < self.renewed_ms || now - self.renewed_ms >= RENEW_MS {
            self.publish(now)?;
            self.renewed_ms = now;
        }

        // Continue a large enumeration instead of letting unrelated files starve later entries.
        let mut scan = match self.scan.take() {
            Some(scan) => scan,
            None => fs::read_dir(&self.directory)?,
        };
        let mut pending = Vec::new();
        let mut scanned = 0;
        for entry in scan.by_ref().take(MAX_SCAN) {
            let entry = entry?;
            scanned += 1;
            if let Some(at_ms) = entry.file_name().to_str().and_then(event_time) {
                pending.push((at_ms, entry.path()));
            }
        }
        if scanned == MAX_SCAN {
            self.scan = Some(scan);
        }
        pending.sort_unstable();
        let now = timestamp()?;
        let mut events = Vec::new();
        for (at_ms, path) in pending {
            let bytes = match files::read(&path) {
                Ok(bytes) => bytes,
                Err(error) if error.kind() == io::ErrorKind::InvalidData => Vec::new(),
                Err(_) => continue,
            };
            // A locked file may be retried.
            // Never return it before the unlink succeeds.
            if fs::remove_file(path).is_err()
                || at_ms < self.started_ms
                || at_ms > now
                || now - at_ms > TTL_MS
            {
                continue;
            }
            if let Some(event) = decode(at_ms, &bytes) {
                events.push(event);
            }
        }
        Ok(events)
    }
}

impl Drop for Inbox {
    fn drop(&mut self) {
        if let Ok(Some(lease)) = lease(&self.source.path)
            && lease.ticket == self.ticket
        {
            drop(fs::remove_file(self.source.path.join(LEASE_NAME)));
        }
        drop(self.scan.take());
        if let Ok(entries) = fs::read_dir(&self.directory) {
            for entry in entries.take(MAX_CLEANUP).flatten() {
                if entry.file_type().is_ok_and(|kind| kind.is_file()) {
                    drop(fs::remove_file(entry.path()));
                }
            }
        }
        drop(self.pin.take());
        drop(fs::remove_dir(&self.directory));
    }
}

fn timestamp() -> io::Result<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_millis()
        .try_into()
        .map_err(io::Error::other)
}

fn lease(directory: &Path) -> io::Result<Option<Lease>> {
    match files::read(&directory.join(LEASE_NAME)) {
        Ok(bytes) => Ok(serde_json::from_slice::<Lease>(&bytes)
            .ok()
            .filter(|lease| hex_id(&lease.ticket))),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::InvalidData
            ) =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

pub fn identifier(name: &str) -> bool {
    name.len() <= MAX_IDENTIFIER
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

fn reserved(name: &str) -> bool {
    matches!(name, "con" | "prn" | "aux" | "nul")
        || matches!(
            name.as_bytes(),
            [b'c', b'o', b'm', b'0'..=b'9'] | [b'l', b'p', b't', b'0'..=b'9']
        )
}

fn hex_id(value: &str) -> bool {
    value.len() == HEX_DIGITS
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

fn event_time(name: &str) -> Option<u64> {
    let (time, id) = name.strip_suffix(".json")?.split_once('-')?;
    if time.len() != TIME_DIGITS || !time.bytes().all(|b| b.is_ascii_digit()) || !hex_id(id) {
        return None;
    }
    time.parse().ok()
}

fn decode(at_ms: u64, bytes: &[u8]) -> Option<Event> {
    // Derived struct deserializers also accept positional arrays, which are not event objects.
    if !bytes.trim_ascii_start().starts_with(b"{") {
        return None;
    }
    let Payload {
        kind,
        text,
        delivery,
    } = serde_json::from_slice(bytes).ok()?;
    if !identifier(&kind)
        || text.trim().is_empty()
        || text.chars().count() > MAX_TEXT
        || text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
    {
        return None;
    }
    Some(Event {
        at_ms,
        kind,
        text,
        delivery,
    })
}
