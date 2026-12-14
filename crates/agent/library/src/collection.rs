use crate::{
    catalog::Catalog,
    paths::{COLLECTION, DATABASE, check, checked_path, key},
};
use indexmap::IndexMap;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Mutex,
};

pub(crate) const PAGE_SIZE: usize = 6;

#[derive(Clone, Default, Deserialize, Serialize, JsonSchema, PartialEq)]
pub struct Details {
    #[serde(default)]
    pub(crate) description: String,
    #[serde(default)]
    pub(crate) tags: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SpaceQuery {
    #[schemars(
        description = "Match all space-separated words in paths, descriptions or tags. Omit to browse."
    )]
    query: Option<String>,
    #[schemars(
        description = "Optional folder relative to data/gpt_space/collection, including subfolders."
    )]
    folder: Option<String>,
    #[serde(default)]
    offset: usize,
    #[serde(default)]
    #[schemars(description = "Force a disk rescan if external changes appear to be missing.")]
    refresh: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct SpacePage {
    pub files: IndexMap<String, Details>,
    pub total: usize,
    pub next_offset: Option<usize>,
}

pub struct Space {
    pub(crate) root: PathBuf,
    access: Mutex<Option<Catalog>>,
}

impl Space {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.join(COLLECTION),
            access: Mutex::new(None),
        }
    }

    pub(crate) fn with_catalog<T>(
        &self,
        refresh: bool,
        operation: impl FnOnce(&mut Catalog) -> io::Result<T>,
    ) -> io::Result<T> {
        check(&self.root)?;
        fs::create_dir_all(&self.root)?;
        for file in [
            DATABASE,
            "index.sqlite3-wal",
            "index.sqlite3-shm",
            "index.sqlite3-journal",
        ] {
            check(&self.root.join(file))?;
        }
        let mut guard = self
            .access
            .lock()
            .unwrap_or_else(|_| panic!("Personal space lock poisoned"));
        if guard.is_none() {
            *guard = Some(Catalog::open(self)?);
        }
        let catalog = guard
            .as_mut()
            .unwrap_or_else(|| panic!("Missing personal space catalog"));
        catalog.sync(self, refresh)?;
        operation(catalog)
    }

    pub fn search(&self, query: SpaceQuery) -> io::Result<SpacePage> {
        let folder = query
            .folder
            .filter(|s| !s.is_empty())
            .map(|s| key(s.trim_end_matches(['/', '\\'])))
            .transpose()?;
        if let Some(name) = &folder {
            checked_path(&self.root, name)?;
        }
        self.with_catalog(query.refresh, |catalog| {
            catalog.search(
                folder.as_deref(),
                query.query.as_deref().unwrap_or_default(),
                query.offset,
            )
        })
    }
}
