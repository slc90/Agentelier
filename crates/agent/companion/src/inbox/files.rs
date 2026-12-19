use std::{
    env,
    fs::{self, File},
    io,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use winsafe::{HFILE, co};

const MAX_BYTES: u64 = 8 * 1024;

pub(super) struct Source {
    pub(super) path: PathBuf,
    _lock: File,
    _parents: Vec<File>,
}

impl Source {
    pub(super) fn acquire(name: &str) -> io::Result<Self> {
        let mut path = env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .ok_or_else(|| io::Error::other("缺少有效的 LOCALAPPDATA 目录"))?;
        let mut parents = vec![pin(&path)?];
        for part in ["Agentelier", "companion", name] {
            path.push(part);
            match fs::create_dir(&path) {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                result => result?,
            }
            parents.push(pin(&path)?);
        }

        // Keep a stable lock file because publishing a lease replaces the JSON file itself.
        let lock = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .custom_flags(co::FILE_FLAG::OPEN_REPARSE_POINT.raw())
            .open(path.join("listener.lock"))
            .map_err(|error| {
                if error.raw_os_error() == Some(co::ERROR::SHARING_VIOLATION.raw() as i32) {
                    io::Error::new(io::ErrorKind::WouldBlock, "事件源正被其他监听器使用")
                } else {
                    error
                }
            })?;
        if linked(&lock.metadata()?) {
            return Err(io::Error::other("监听锁不能是链接"));
        }
        Ok(Self {
            path,
            _lock: lock,
            _parents: parents,
        })
    }
}

fn linked(metadata: &fs::Metadata) -> bool {
    metadata.file_attributes() & co::FILE_ATTRIBUTE::REPARSE_POINT.raw() != 0
}

// Denying delete sharing prevents a checked directory from being swapped for a junction.
pub(super) fn pin(path: &Path) -> io::Result<File> {
    let directory = File::options()
        .read(true)
        .share_mode((co::FILE_SHARE::READ | co::FILE_SHARE::WRITE).raw())
        .custom_flags((co::FILE_FLAG::OPEN_REPARSE_POINT | co::FILE_FLAG::BACKUP_SEMANTICS).raw())
        .open(path)?;
    let metadata = directory.metadata()?;
    if !metadata.is_dir() || linked(&metadata) {
        return Err(io::Error::other("信箱路径必须为普通目录"));
    }
    Ok(directory)
}

fn system_error(error: co::ERROR) -> io::Error {
    io::Error::from_raw_os_error(error.raw() as i32)
}

pub(super) fn read(path: &Path) -> io::Result<Vec<u8>> {
    let name = path.to_str().ok_or(io::ErrorKind::InvalidInput)?;
    let (file, _) = HFILE::CreateFile(
        name,
        co::GENERIC::READ,
        Some(co::FILE_SHARE::READ),
        None,
        co::DISPOSITION::OPEN_EXISTING,
        co::FILE_ATTRIBUTE::NORMAL,
        Some(co::FILE_FLAG::OPEN_REPARSE_POINT),
        None,
        None,
    )
    .map_err(system_error)?;
    // Check hard links and reparse points on the same handle that supplies the content.
    let info = file.GetFileInformationByHandle().map_err(system_error)?;
    if info.nNumberOfLinks != 1 || info.dwFileAttributes.has(co::FILE_ATTRIBUTE::REPARSE_POINT) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "拒绝读取链接",
        ));
    }
    if info.nFileSize() > MAX_BYTES {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = vec![0; info.nFileSize() as usize];
    if file.ReadFile(&mut bytes).map_err(system_error)? as usize != bytes.len() {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(bytes)
}
