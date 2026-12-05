use super::{SessionId, SessionStore};
use std::{collections::HashMap, fs, io, path::PathBuf};

const PARKED_SUFFIX: &str = ".deleting";

fn parked_path(store: &SessionStore, id: SessionId) -> PathBuf {
    store.directory.join(format!("{id}{PARKED_SUFFIX}"))
}

pub(super) fn recover(store: &SessionStore, id: SessionId) -> io::Result<()> {
    let parked = parked_path(store, id);
    if !parked.try_exists()? {
        return Ok(());
    }
    match fs::remove_dir_all(parked) {
        Err(reason) if reason.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

pub(super) fn recover_all(store: &SessionStore) -> io::Result<HashMap<SessionId, io::Error>> {
    let mut failed = HashMap::new();
    let entries = match fs::read_dir(&store.directory) {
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
    recover(store, id)?;
    // The rename commits deletion before any files are removed.
    match fs::rename(store.session_dir(id), parked_path(store, id)) {
        Err(reason) if reason.kind() == io::ErrorKind::NotFound => Ok(()),
        result => {
            result?;
            recover(store, id)
        }
    }
}
