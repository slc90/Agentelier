use super::{SessionId, SessionStore};
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io,
    os::windows::fs::OpenOptionsExt,
    path::Path,
};

const PARKED_SUFFIX: &str = ".deleting.jsonl";

fn deletion_guard(base: &Path) -> io::Result<Option<File>> {
    // Exclude another reader, writer or recovery while still allowing us to unlink the base.
    const FILE_SHARE_DELETE: u32 = 4;
    match OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_DELETE)
        .open(base)
    {
        Err(reason) if reason.kind() == io::ErrorKind::NotFound => Ok(None),
        result => result.map(Some),
    }
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(reason) if reason.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

pub(super) fn recover(store: &SessionStore, id: SessionId) -> io::Result<()> {
    let parked = store.files.0.join(format!("{id}{PARKED_SUFFIX}"));
    if !parked.try_exists()? {
        return Ok(());
    }
    let base = store.files.path(id);
    let guard = deletion_guard(&base)?;
    recover_guarded(store, id, &parked, guard.as_ref())
}

fn recover_guarded(
    store: &SessionStore,
    id: SessionId,
    parked: &Path,
    base: Option<&File>,
) -> io::Result<()> {
    if !parked.try_exists()? {
        return Ok(());
    }
    if base.is_none() {
        return remove_if_present(parked);
    }
    let journal = store.log_path(id);
    if journal.try_exists()? {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("会话 {id} 同时存在原日志和待恢复日志"),
        ));
    }
    fs::rename(parked, journal)
}

pub(super) fn recover_all(store: &SessionStore) -> io::Result<HashMap<SessionId, io::Error>> {
    let mut failed = HashMap::new();
    let entries = match fs::read_dir(&store.files.0) {
        Err(reason) if reason.kind() == io::ErrorKind::NotFound => return Ok(failed),
        result => result?,
    };
    for entry in entries {
        let name = entry?.file_name();
        if let Some(id) = name
            .to_str()
            .and_then(|name| name.strip_suffix(PARKED_SUFFIX))
            .and_then(|stem| stem.parse().ok())
            && let Err(reason) = recover(store, id)
        {
            failed.insert(id, reason);
        }
    }
    Ok(failed)
}

pub(super) fn delete(store: &SessionStore, id: SessionId) -> io::Result<()> {
    let base = store.files.path(id);
    let guard = deletion_guard(&base)?;
    let parked = store.files.0.join(format!("{id}{PARKED_SUFFIX}"));
    recover_guarded(store, id, &parked, guard.as_ref())?;
    remove_if_present(&store.summary_path(id))?;
    // Keep the journal recoverable until removal of the base commits the deletion.
    let moved = match fs::rename(store.log_path(id), &parked) {
        Ok(()) => true,
        Err(reason) if reason.kind() == io::ErrorKind::NotFound => false,
        Err(reason) => return Err(reason),
    };
    if let Err(reason) = remove_if_present(&base) {
        if moved {
            recover_guarded(store, id, &parked, guard.as_ref())?;
        }
        return Err(reason);
    }
    if moved {
        remove_if_present(&parked)?;
    }
    Ok(())
}
