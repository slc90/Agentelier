use super::{Entry, File, ReplyStatus, SessionId, SessionStore, TurnId, invalid, read_entry};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    io::{BufReader, Read, Seek, SeekFrom},
};

#[derive(Serialize)]
#[serde(tag = "role", content = "text", rename_all = "snake_case")]
pub enum SavedExchange {
    User(String),
    Assistant(String),
}

pub struct SavedTurn {
    pub id: TurnId,
    pub ended_at: u64,
    pub messages: Vec<SavedExchange>,
}

pub struct SavedTurnRange {
    pub session: SessionId,
    pub from: u64,
    pub through: u64,
    pub turns: Vec<SavedTurn>,
}

const TURNS_PER_RANGE: usize = 16;
const JOURNAL_TAIL_BYTES: usize = 8_192;

impl SessionStore {
    pub fn with_memory_sources<T>(
        &self,
        apply: impl FnOnce(&BTreeSet<SessionId>) -> io::Result<T>,
    ) -> io::Result<T> {
        let _guard = self.lock();
        let sessions = self.ordinary_session_ids()?.into_iter().collect();
        apply(&sessions)
    }

    pub fn memory_start_positions(&self) -> io::Result<BTreeMap<SessionId, u64>> {
        let _guard = self.lock();
        self.ordinary_session_ids()?
            .into_iter()
            .map(|id| {
                let mut log = self.memory_log(id)?;
                let position = log.as_mut().map(complete_end).transpose()?.unwrap_or(0);
                Ok((id, position))
            })
            .collect()
    }

    pub fn scan_memory_turns(
        &self,
        positions: &BTreeMap<SessionId, u64>,
    ) -> io::Result<Vec<SavedTurnRange>> {
        let _guard = self.lock();
        self.ordinary_session_ids()?
            .into_iter()
            .map(|session| {
                let from = positions.get(&session).copied().unwrap_or_default();
                let range = SavedTurnRange {
                    session,
                    from,
                    through: from,
                    turns: Vec::new(),
                };
                match self.memory_log(session)? {
                    Some(file) => scan_range(file, range),
                    None if from == 0 => Ok(range),
                    None => Err(invalid(format!("会话 {session} 的已扫描日志不存在"))),
                }
            })
            .collect()
    }

    fn ordinary_session_ids(&self) -> io::Result<Vec<SessionId>> {
        let directories = match fs::read_dir(&self.directory) {
            Ok(directories) => directories,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut ids = Vec::new();
        for entry in directories {
            let entry = entry?;
            if entry.file_type()?.is_dir()
                && let Some(id) = entry
                    .file_name()
                    .to_str()
                    .and_then(|name| name.parse().ok())
                && self.base_path(id).try_exists()?
            {
                ids.push(id);
            }
        }
        ids.sort_unstable();
        Ok(ids)
    }

    fn memory_log(&self, id: SessionId) -> io::Result<Option<File>> {
        match File::open(self.log_path(id)) {
            Ok(file) => Ok(Some(file)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }
}

fn complete_end(file: &mut File) -> io::Result<u64> {
    let mut end = file.metadata()?.len();
    let mut buffer = [0; JOURNAL_TAIL_BYTES];
    while end > 0 {
        let start = end.saturating_sub(JOURNAL_TAIL_BYTES as u64);
        let size = (end - start) as usize;
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut buffer[..size])?;
        if let Some(last_newline) = buffer[..size].iter().rposition(|byte| *byte == b'\n') {
            return Ok(start + last_newline as u64 + 1);
        }
        end = start;
    }
    Ok(0)
}

fn scan_range(mut file: File, mut range: SavedTurnRange) -> io::Result<SavedTurnRange> {
    if range.from > 0 {
        file.seek(SeekFrom::Start(range.from - 1))?;
        let mut byte = [0];
        file.read_exact(&mut byte)?;
        if byte != *b"\n" {
            return Err(invalid(format!(
                "会话 {} 的记忆游标未对齐日志记录",
                range.session
            )));
        }
    }
    let mut reader = BufReader::new(file);
    let mut bytes = Vec::new();
    let mut offset = range.from;
    let mut current: Option<(TurnId, Vec<SavedExchange>)> = None;
    while let Some(entry) = read_entry(&mut reader, &mut bytes, range.session, offset)? {
        offset += bytes.len() as u64;
        match entry {
            Entry::TurnStarted { turn } => {
                if current.replace((turn, Vec::new())).is_some() {
                    return Err(invalid(format!(
                        "会话 {} 的扫描范围有重叠轮次",
                        range.session
                    )));
                }
            }
            Entry::UserAccepted { turn, message, .. } => {
                if let Some((_, messages)) = current.as_mut().filter(|(id, _)| *id == turn) {
                    messages.push(SavedExchange::User(message.text));
                }
            }
            Entry::ResponseRecorded { turn, reply, .. } => {
                if !reply.text.is_empty()
                    && let Some((_, messages)) = current.as_mut().filter(|(id, _)| *id == turn)
                {
                    messages.push(SavedExchange::Assistant(reply.text));
                }
            }
            Entry::TurnEnded {
                turn,
                status,
                ended_at,
            } if current.as_ref().is_some_and(|(id, _)| *id == turn) => {
                let (_, messages) = current
                    .take()
                    .unwrap_or_else(|| panic!("Active scanned turn disappeared"));
                if status == ReplyStatus::Completed
                    && let Some(ended_at) = ended_at
                    && messages
                        .iter()
                        .any(|line| matches!(line, SavedExchange::User(_)))
                {
                    range.turns.push(SavedTurn {
                        id: turn,
                        ended_at,
                        messages,
                    });
                }
            }
            _ => {}
        }
        if current.is_none() {
            range.through = offset;
            if range.turns.len() == TURNS_PER_RANGE {
                break;
            }
        }
    }
    Ok(range)
}
