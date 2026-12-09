use super::{SessionId, SessionStore};
use agentelier_agent_records::{read_record, temporary_record, temporary_write};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};

pub(super) const ATTACHMENTS: &str = "attachments";
const INDEX: &str = "index.json";

pub enum AttachmentCopy {
    Stored,
    Existing(File),
}

impl SessionStore {
    pub fn open_attachment(&self, id: SessionId, source: &str) -> io::Result<Option<File>> {
        let _guard = self.lock();
        fs::metadata(self.base_path(id))?;
        let directory = self.session_dir(id).join(ATTACHMENTS);
        read_index(&directory)?
            .get(source)
            .map(|&number| File::open(asset_path(&directory, number)))
            .transpose()
    }

    pub fn save_attachment(
        &self,
        id: SessionId,
        source: &str,
        bytes: &[u8],
    ) -> io::Result<AttachmentCopy> {
        let _guard = self.lock();
        let _session = self.base_for_write(id)?;
        let directory = self.session_dir(id).join(ATTACHMENTS);
        let mut index = read_index(&directory)?;
        if let Some(&number) = index.get(source) {
            return File::open(asset_path(&directory, number)).map(AttachmentCopy::Existing);
        }
        let number = index.len();
        let path = asset_path(&directory, number);
        index.insert(source.to_owned(), number);
        fs::create_dir_all(&directory)?;
        let catalog = temporary_record(&directory, &index)?;
        temporary_write(&directory, |file| file.write_all(bytes))?
            .persist(&path)
            .map_err(|error| error.error)?;
        // Index publication only happens after the image bytes are in place.
        // A retry after interruption reuses the same path for an unpublished image.
        catalog
            .persist(directory.join(INDEX))
            .map_err(|error| error.error)?;
        Ok(AttachmentCopy::Stored)
    }
}

fn asset_path(directory: &Path, number: usize) -> PathBuf {
    directory.join(format!("{number}.image"))
}

fn read_index(directory: &Path) -> io::Result<BTreeMap<String, usize>> {
    match read_record(&directory.join(INDEX)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        result => result,
    }
}
