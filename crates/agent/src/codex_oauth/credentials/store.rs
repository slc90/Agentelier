use super::{CodexAccountSummary, CodexCredentials, TokenSet};
use serde::{Deserialize, Serialize};
use std::{
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

const FILE_NAME: &str = "codex-oauth.json";
const LOCK_NAME: &str = ".codex-oauth.lock";
const MAX_RECORD_BYTES: u64 = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredentialDirectoryError {
    Relative,
    Missing,
    NotDirectory,
    Inaccessible,
}

impl fmt::Display for CredentialDirectoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Relative => "登录凭据目录必须使用绝对路径",
            Self::Missing => "登录凭据目录不存在",
            Self::NotDirectory => "所选路径不是登录凭据目录",
            Self::Inaccessible => "无法读取或写入登录凭据目录",
        })
    }
}

impl std::error::Error for CredentialDirectoryError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredentialStoreError {
    Directory(CredentialDirectoryError),
    Read,
    Invalid,
    Write,
}

impl fmt::Display for CredentialStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Directory(reason) => reason.fmt(f),
            Self::Read => f.write_str("无法读取 Codex 凭据文件"),
            Self::Invalid => f.write_str("Codex 凭据文件的格式或内容无效"),
            Self::Write => f.write_str("无法保存 Codex 凭据"),
        }
    }
}

impl std::error::Error for CredentialStoreError {}

#[derive(Deserialize)]
struct Record {
    tokens: StoredTokens,
    summary: CodexAccountSummary,
}

#[derive(Deserialize)]
struct StoredTokens {
    #[serde(flatten)]
    values: TokenSet,
    expires_at: u64,
}

pub struct CredentialStore {
    directory: PathBuf,
}

impl CredentialStore {
    pub fn new(directory: PathBuf) -> Self {
        Self { directory }
    }

    pub fn check_directory(directory: &Path) -> Result<(), CredentialDirectoryError> {
        use CredentialDirectoryError::{Inaccessible, Missing, NotDirectory, Relative};
        if !directory.is_absolute() {
            return Err(Relative);
        }
        let metadata = directory.metadata().map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => Missing,
            io::ErrorKind::NotADirectory => NotDirectory,
            _ => Inaccessible,
        })?;
        if !metadata.is_dir() {
            return Err(NotDirectory);
        }
        fs::read_dir(directory)
            .and_then(|mut entries| entries.next().transpose())
            .map_err(|_| Inaccessible)?;
        NamedTempFile::with_prefix_in(".codex-probe-", directory)
            .and_then(NamedTempFile::close)
            .map_err(|_| Inaccessible)
    }

    pub fn load(&self) -> Result<Option<CodexCredentials>, CredentialStoreError> {
        self.check()?;
        self.read_record()
    }

    pub fn save(&self, credentials: &CodexCredentials) -> Result<(), CredentialStoreError> {
        let _lock = self.lock_writer()?;
        self.write_record(credentials)
    }

    pub fn replace_if_current(
        &self,
        expected: &CodexCredentials,
        replacement: &CodexCredentials,
    ) -> Result<bool, CredentialStoreError> {
        let _lock = self.lock_writer()?;
        if self.read_record()?.as_ref() != Some(expected) {
            return Ok(false);
        }
        self.write_record(replacement)?;
        Ok(true)
    }

    fn check(&self) -> Result<(), CredentialStoreError> {
        Self::check_directory(&self.directory).map_err(CredentialStoreError::Directory)
    }

    fn lock_writer(&self) -> Result<File, CredentialStoreError> {
        self.check()?;
        // Lock a stable file so replacement cannot detach another writer from the lock.
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.directory.join(LOCK_NAME))
            .map_err(|_| CredentialStoreError::Write)?;
        file.lock().map_err(|_| CredentialStoreError::Write)?;
        Ok(file)
    }

    fn read_record(&self) -> Result<Option<CodexCredentials>, CredentialStoreError> {
        let file = match File::open(self.directory.join(FILE_NAME)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                self.check()?;
                return Ok(None);
            }
            Err(_) => return Err(CredentialStoreError::Read),
        };
        let mut bytes = Vec::new();
        file.take(MAX_RECORD_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| CredentialStoreError::Read)?;
        if bytes.len() as u64 > MAX_RECORD_BYTES {
            return Err(CredentialStoreError::Invalid);
        }
        let record: Record =
            serde_json::from_slice(&bytes).map_err(|_| CredentialStoreError::Invalid)?;
        let expiry = record.tokens.expires_at;
        let (credentials, _) = CodexCredentials::from_tokens(record.tokens.values, expiry)
            .map_err(|_| CredentialStoreError::Invalid)?;
        if credentials.summary != record.summary || credentials.expires_at() != expiry {
            return Err(CredentialStoreError::Invalid);
        }
        Ok(Some(credentials))
    }

    fn write_record(&self, credentials: &CodexCredentials) -> Result<(), CredentialStoreError> {
        #[derive(Serialize)]
        struct RecordRef<'a> {
            tokens: TokensRef<'a>,
            summary: &'a CodexAccountSummary,
        }
        #[derive(Serialize)]
        struct TokensRef<'a> {
            #[serde(flatten)]
            values: &'a TokenSet,
            expires_at: u64,
        }
        let bytes = serde_json::to_vec(&RecordRef {
            tokens: TokensRef {
                values: &credentials.tokens,
                expires_at: credentials.expires_at,
            },
            summary: credentials.summary(),
        })
        .unwrap_or_else(|_| panic!("Codex credentials contain only JSON fields"));
        if bytes.len() as u64 > MAX_RECORD_BYTES {
            return Err(CredentialStoreError::Invalid);
        }
        let mut file = NamedTempFile::with_prefix_in(".codex-oauth-", &self.directory)
            .map_err(|_| CredentialStoreError::Write)?;
        file.write_all(&bytes)
            .and_then(|()| file.as_file().sync_all())
            .map_err(|_| CredentialStoreError::Write)?;
        file.persist(self.directory.join(FILE_NAME))
            .map_err(|_| CredentialStoreError::Write)?;
        Ok(())
    }
}
