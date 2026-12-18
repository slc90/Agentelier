use rusqlite::{Connection, ErrorCode, OpenFlags};
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
    thread,
    time::Duration,
};

const PAGES_PER_BATCH: u32 = 32;
const BATCH_PAUSE: Duration = Duration::from_millis(100);

pub(super) enum Mode {
    Incremental,
    Legacy,
}

enum Next {
    Idle,
    Continue,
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
    if matches!(mode, Mode::Legacy) || free == 0 {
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
