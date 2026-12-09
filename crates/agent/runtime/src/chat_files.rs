use agentelier_agent_projects::{ProjectId, ProjectStore};
use std::{
    fmt, fs, io,
    ops::Range,
    os::windows::fs::MetadataExt,
    path::{Component, Path, PathBuf},
};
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

#[derive(Debug)]
pub struct FileReferenceError {
    pub relative_path: String,
    pub reason: String,
}

impl fmt::Display for FileReferenceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "文件引用「{}」无法使用：{}",
            self.relative_path, self.reason
        )
    }
}

impl std::error::Error for FileReferenceError {}

impl FileReference {
    fn error(&self, reason: impl Into<String>) -> FileReferenceError {
        FileReferenceError {
            relative_path: self.relative_path.clone(),
            reason: reason.into(),
        }
    }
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

pub(crate) fn validate(
    scope: Option<ChatFileScope>,
    projects: &ProjectStore,
    text: &str,
    references: &[FileReference],
) -> Result<(), FileReferenceError> {
    let Some(first) = references.first() else {
        return Ok(());
    };
    let scope = scope.ok_or_else(|| first.error("目标会话没有工作目录，请重新选择文件。"))?;
    if let Some(changed) = references
        .iter()
        .find(|reference| reference.directory != scope.directory)
    {
        return Err(changed.error("目标会话的工作目录已经改变，请重新选择文件。"));
    }
    let roots = scope
        .roots(projects)
        .map_err(|error| first.error(format!("无法确定目标会话的查询范围：{error}")))?
        .ok_or_else(|| first.error("工作目录与项目目录没有重叠，所选文件已不在可访问范围内。"))?;
    let mut previous_end = 0;
    for reference in references {
        if reference.range.start < previous_end {
            return Err(reference.error("草稿中的文件引用区间重叠，请重新选择文件。"));
        }
        previous_end = reference.range.end;
        if text.get(reference.range.clone()) != Some(reference.relative_path.as_str()) {
            return Err(reference.error("路径与当前草稿不一致，请重新选择文件。"));
        }
        let relative = Path::new(&reference.relative_path);
        if relative.as_os_str().is_empty()
            || !relative
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
        {
            return Err(reference.error("路径不是有效的相对文件路径。"));
        }
        let path = roots
            .directory
            .join(relative)
            .canonicalize()
            .map_err(|error| reference.error(format!("无法定位文件：{error}")))?;
        if !path.starts_with(&roots.search) {
            return Err(reference.error("文件已不在目标会话允许访问的范围内。"));
        }
        let metadata = path
            .metadata()
            .map_err(|error| reference.error(format!("无法检查文件：{error}")))?;
        if !metadata.is_file() {
            return Err(reference.error("该路径当前未指向普通文件。"));
        }
        fs::File::open(path).map_err(|error| reference.error(format!("无法读取文件：{error}")))?;
    }
    Ok(())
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
