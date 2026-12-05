use agentelier_agent_records::{read_record, temporary_record};
use serde::{Serialize, de::DeserializeOwned};
use std::{fs, io, path::PathBuf};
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
