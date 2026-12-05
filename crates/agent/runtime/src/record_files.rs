use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use tempfile::NamedTempFile;
use uuid::Uuid;

pub(super) struct RecordFiles(pub(super) PathBuf);

impl RecordFiles {
    pub(super) fn ids(&self) -> io::Result<Vec<Uuid>> {
        let files = match fs::read_dir(&self.0) {
            Ok(files) => files,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut ids = Vec::new();
        for entry in files {
            let path = entry?.path();
            if path.extension().is_some_and(|ext| ext == "json")
                && let Some(id) = path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .and_then(|stem| stem.parse().ok())
            {
                ids.push(id);
            }
        }
        Ok(ids)
    }

    pub(super) fn read<T: DeserializeOwned>(&self, id: Uuid) -> io::Result<T> {
        read_record(&self.path(id))
    }

    pub(super) fn create(&self, id: Uuid, record: &impl Serialize) -> io::Result<()> {
        fs::create_dir_all(&self.0)?;
        temporary_record(&self.0, record)?
            .persist_noclobber(self.path(id))
            .map_err(|error| error.error)?;
        Ok(())
    }

    pub(super) fn replace(&self, id: Uuid, record: &impl Serialize) -> io::Result<()> {
        temporary_record(&self.0, record)?
            .persist(self.path(id))
            .map_err(|error| error.error)?;
        Ok(())
    }

    pub(super) fn remove(&self, id: Uuid) -> io::Result<()> {
        fs::remove_file(self.path(id))
    }

    pub(super) fn path(&self, id: Uuid) -> PathBuf {
        self.0.join(format!("{id}.json"))
    }
}

pub(super) fn read_record<T: DeserializeOwned>(path: &Path) -> io::Result<T> {
    let file = fs::File::open(path)?;
    Ok(serde_json::from_reader(io::BufReader::new(file))?)
}

pub(super) fn temporary_record(
    directory: &Path,
    record: &impl Serialize,
) -> io::Result<NamedTempFile> {
    temporary_write(directory, |file| {
        serde_json::to_writer(file, record)?;
        Ok(())
    })
}

pub(super) fn temporary_write(
    directory: &Path,
    write: impl FnOnce(&mut NamedTempFile) -> io::Result<()>,
) -> io::Result<NamedTempFile> {
    let mut file = NamedTempFile::new_in(directory)?;
    write(&mut file)?;
    file.flush()?;
    file.as_file().sync_all()?;
    Ok(file)
}

pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_else(|reason| panic!("System clock precedes Unix epoch: {reason}"))
        .as_millis()
        .try_into()
        .unwrap_or_else(|_| panic!("Record timestamp overflow"))
}
