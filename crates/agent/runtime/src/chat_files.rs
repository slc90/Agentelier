use agentelier_agent_projects::{ProjectId, ProjectStore};
use std::{fs, io, ops::Range, os::windows::fs::MetadataExt, path::PathBuf};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatFileScope {
    pub directory: PathBuf,
    pub project_id: Option<ProjectId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileReference {
    pub relative_path: String,
    pub directory: PathBuf,
    pub range: Range<usize>,
}

pub(crate) struct SearchRoots {
    pub(crate) directory: PathBuf,
    pub(crate) search: PathBuf,
}

impl ChatFileScope {
    pub(crate) fn roots(&self, projects: &ProjectStore) -> io::Result<Option<SearchRoots>> {
        let directory = self.directory.canonicalize()?;
        let project = self
            .project_id
            .map(|id| projects.load(id))
            .transpose()?
            .and_then(|project| project.default_directory);
        let search = if let Some(project) = project {
            let project = project.canonicalize()?;
            if project.starts_with(&directory) {
                project
            } else if directory.starts_with(project) {
                directory.clone()
            } else {
                return Ok(None);
            }
        } else {
            directory.clone()
        };
        Ok(Some(SearchRoots { directory, search }))
    }
}

pub(crate) fn candidates(scope: &ChatFileScope, projects: &ProjectStore) -> Vec<String> {
    let Ok(Some(roots)) = scope.roots(projects) else {
        return Vec::new();
    };
    let mut pending = vec![roots.search];
    let mut paths = Vec::new();
    while let Some(directory) = pending.pop() {
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            // Reparse points can lead outside the search root or back into an ancestor.
            if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
                continue;
            }
            let path = entry.path();
            if metadata.is_dir() {
                pending.push(path);
            } else if metadata.is_file() {
                let relative = path
                    .strip_prefix(&roots.directory)
                    .unwrap_or_else(|_| panic!("Chat file escaped its enumeration root: {path:?}"));
                if let Some(path) = relative.to_str() {
                    paths.push(path.replace('\\', "/"));
                }
            }
        }
    }
    paths.sort_unstable();
    paths
}
