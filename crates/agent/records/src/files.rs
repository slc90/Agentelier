use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs,
    io::{self, Write},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
use tempfile::NamedTempFile;

pub fn read_record<T: DeserializeOwned>(path: &Path) -> io::Result<T> {
    let file = fs::File::open(path)?;
    Ok(serde_json::from_reader(io::BufReader::new(file))?)
}

pub fn temporary_record(directory: &Path, record: &impl Serialize) -> io::Result<NamedTempFile> {
    temporary_write(directory, |file| {
        serde_json::to_writer(file, record)?;
        Ok(())
    })
}

pub fn temporary_write(
    directory: &Path,
    write: impl FnOnce(&mut NamedTempFile) -> io::Result<()>,
) -> io::Result<NamedTempFile> {
    let mut file = NamedTempFile::new_in(directory)?;
    write(&mut file)?;
    file.flush()?;
    file.as_file().sync_all()?;
    Ok(file)
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_else(|reason| panic!("System clock precedes Unix epoch: {reason}"))
        .as_millis()
        .try_into()
        .unwrap_or_else(|_| panic!("Record timestamp overflow"))
}
