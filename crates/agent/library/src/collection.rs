use crate::{
    catalog::Catalog,
    paths::{COLLECTION, DATABASE, check, indexed_name},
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
        description = "Optional folder relative to data/lumi_space/collection, including subfolders."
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
    pub fn sticker_page(&self, offset: usize) -> io::Result<(Vec<PathBuf>, Option<usize>)> {
        self.with_catalog(offset == 0, |catalog| {
            let page = catalog.search(Some("表情包"), "", offset)?;
            let files = page
                .files
                .keys()
                .map(|path| {
                    let name = indexed_name(&self.root, path)?;
                    crate::paths::checked_path(&self.root, &name)
                })
                .collect::<io::Result<_>>()?;
            Ok((files, page.next_offset))
        })
    }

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
        self.with_catalog(query.refresh, |catalog| {
            let folder = query
                .folder
                .filter(|s| !s.is_empty())
                .map(|s| indexed_name(&self.root, s.trim_end_matches(['/', '\\'])))
                .transpose()?;
            catalog.search(
                folder.as_deref(),
                query.query.as_deref().unwrap_or_default(),
                query.offset,
            )
        })
    }
}
