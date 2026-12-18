use crate::paths::{DATABASE, check};
use rusqlite::{Connection, ErrorCode, OpenFlags};
use std::{
    fs, io,
    os::windows::{fs::MetadataExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    Storage::FileSystem::FILE_ATTRIBUTE_COMPRESSED, System::Threading::CREATE_NO_WINDOW,
};

const PAGES_PER_BATCH: u32 = 32;
const BATCH_PAUSE: Duration = Duration::from_millis(100);
const MIN_COMPRESSION_PAGES: u32 = 64;
const COMPRESSION_TIMEOUT: Duration = Duration::from_secs(30);

pub(super) enum Mode {
    Incremental,
    Legacy,
}

enum Next {
    Idle,
    Continue,
    Compress,
}

pub(super) fn configure(db: &Connection) -> rusqlite::Result<Mode> {
    // A database created without pointer maps cannot acquire them without a full VACUUM.
    if db.query_row("PRAGMA page_count", [], |row| row.get::<_, u32>(0))? == 0 {
        db.execute_batch("PRAGMA auto_vacuum=INCREMENTAL")?;
    }
    let has_pointer_maps: bool = db.query_row("PRAGMA auto_vacuum", [], |row| row.get(0))?;
    if has_pointer_maps {
        Ok(Mode::Incremental)
    } else {
        db.execute_batch("PRAGMA secure_delete=ON")?;
        Ok(Mode::Legacy)
    }
}

pub(super) struct Reclaimer {
    send: Option<SyncSender<()>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Reclaimer {
    pub(super) fn start(path: PathBuf, mode: Mode) -> Self {
        let (send, requests) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("collection-reclaim".into())
            .spawn(move || {
                tracing::debug!("资料库索引回收线程已启动");
                if let Err(error) = run(&path, mode, requests) {
                    tracing::error!(%error, "资料库索引回收失败，下次打开索引时重试");
                }
                tracing::debug!("资料库索引回收线程已结束");
            });
        match worker {
            Ok(worker) => Self {
                send: Some(send),
                worker: Some(worker),
            },
            Err(error) => {
                tracing::error!(%error, "无法启动资料库索引回收线程，下次打开索引时重试");
                Self {
                    send: None,
                    worker: None,
                }
            }
        }
    }

    pub(super) fn request(&mut self) {
        if let Some(send) = &self.send
            && let Err(mpsc::TrySendError::Disconnected(())) = send.try_send(())
        {
            self.send = None;
        }
    }
}

impl Drop for Reclaimer {
    fn drop(&mut self) {
        self.send = None;
        if let Some(worker) = self.worker.take() {
            worker
                .join()
                .unwrap_or_else(|_| panic!("Collection index reclaimer panicked"));
        }
    }
}

fn run(path: &Path, mode: Mode, requests: Receiver<()>) -> rusqlite::Result<()> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    db.busy_timeout(Duration::ZERO)?;
    while requests.recv().is_ok() {
        loop {
            thread::sleep(BATCH_PAUSE);
            if requests.try_recv() == Err(TryRecvError::Disconnected) {
                return Ok(());
            }
            match batch(&db, &mode) {
                Ok(Next::Compress) => {
                    drop(db);
                    if let Err(error) = compress(path, &requests) {
                        tracing::warn!(%error, "旧资料库索引未完成 NTFS 压缩，下次打开时重新检查");
                    }
                    return Ok(());
                }
                Ok(Next::Continue) => continue,
                Ok(Next::Idle) => break,
                Err(error)
                    if matches!(
                        error.sqlite_error_code(),
                        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
                    ) =>
                {
                    continue;
                }
                Err(error) => return Err(error),
            }
        }
    }
    Ok(())
}

fn batch(db: &Connection, mode: &Mode) -> rusqlite::Result<Next> {
    let free: u32 = db.query_row("PRAGMA freelist_count", [], |row| row.get(0))?;
    if matches!(mode, Mode::Legacy) {
        return Ok(if free >= MIN_COMPRESSION_PAGES {
            Next::Compress
        } else {
            Next::Idle
        });
    }
    if free == 0 {
        return Ok(Next::Idle);
    }
    // SQLite yields a row per step. execute_batch would stop after the first page.
    let mut stmt = db.prepare(&format!("PRAGMA incremental_vacuum({PAGES_PER_BATCH})"))?;
    let mut rows = stmt.query([])?;
    let mut progressed = false;
    while rows.next()?.is_some() {
        progressed = true;
    }
    Ok(if progressed && free > PAGES_PER_BATCH {
        Next::Continue
    } else {
        Next::Idle
    })
}

fn compress(path: &Path, requests: &Receiver<()>) -> io::Result<()> {
    let root = path
        .parent()
        .unwrap_or_else(|| panic!("Missing collection root"));
    check(root)?;
    check(path)?;
    let metadata = fs::metadata(path)?;
    if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_COMPRESSED.0 != 0 {
        return Ok(());
    }
    let system =
        winsafe::GetSystemDirectory().map_err(|error| io::Error::other(error.to_string()))?;
    let mut child = Command::new(Path::new(&system).join("compact.exe"))
        .current_dir(root)
        .args(["/C", "/A", "/Q", DATABASE])
        .creation_flags(CREATE_NO_WINDOW.0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let start = Instant::now();
    tracing::debug!("旧资料库索引 NTFS 压缩已启动");
    loop {
        if let Some(status) = child.try_wait()? {
            if !status.success()
                || fs::metadata(path)?.file_attributes() & FILE_ATTRIBUTE_COMPRESSED.0 == 0
            {
                return Err(io::Error::other(format!("未启用文件压缩：{status}")));
            }
            tracing::debug!("旧资料库索引已启用 NTFS 压缩");
            return Ok(());
        }
        let cancelled = requests.try_recv() == Err(TryRecvError::Disconnected);
        if cancelled || start.elapsed() >= COMPRESSION_TIMEOUT {
            child.kill()?;
            child.wait()?;
            if cancelled {
                tracing::debug!("旧资料库索引 NTFS 压缩已取消");
                return Ok(());
            }
            return Err(io::ErrorKind::TimedOut.into());
        }
        thread::sleep(BATCH_PAUSE);
    }
}
