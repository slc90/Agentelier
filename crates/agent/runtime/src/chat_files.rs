use agentelier_agent_projects::{ProjectId, ProjectStore};
use std::{
    collections::{HashMap, VecDeque},
    fmt, fs, io,
    ops::Range,
    os::windows::fs::MetadataExt,
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use tokio_util::sync::{CancellationToken, DropGuard};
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

#[derive(Clone, PartialEq, Eq, Hash)]
struct SearchRoots {
    directory: PathBuf,
    search: PathBuf,
}

impl ChatFileScope {
    fn roots(&self, projects: &ProjectStore) -> io::Result<Option<SearchRoots>> {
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

const CACHED_SCOPES: usize = 4;
const BATCH_INTERVAL: Duration = Duration::from_millis(50);

#[derive(Clone)]
pub struct ChatFileCandidate {
    pub path: Arc<str>,
    pub folded_path: Arc<str>,
}

#[derive(Clone)]
pub enum ChatFileUpdate {
    Cached(Arc<[ChatFileCandidate]>),
    Batch(Arc<[ChatFileCandidate]>),
    Finished(Arc<[ChatFileCandidate]>),
}

pub struct ChatFileQuery {
    id: u64,
    _cancel: DropGuard,
}

impl ChatFileQuery {
    pub(crate) fn new(id: u64, cancellation: CancellationToken) -> Self {
        Self {
            id,
            _cancel: cancellation.drop_guard(),
        }
    }

    pub fn id(&self) -> u64 {
        self.id
    }
}

pub(crate) struct FileQueryListener {
    pub(crate) id: u64,
    pub(crate) cancellation: CancellationToken,
}

#[derive(Default)]
pub(crate) struct FileCatalogs(Mutex<CatalogState>);

#[derive(Default)]
struct CatalogState {
    recent: VecDeque<(SearchRoots, Arc<[ChatFileCandidate]>)>,
    active: HashMap<SearchRoots, Scan>,
}

struct Scan {
    listeners: Vec<FileQueryListener>,
    paths: Vec<ChatFileCandidate>,
    snapshot: Option<Arc<[ChatFileCandidate]>>,
}

impl FileCatalogs {
    pub(crate) fn query(
        &self,
        scope: &ChatFileScope,
        projects: &ProjectStore,
        listener: FileQueryListener,
        shutdown: &CancellationToken,
        deliver: impl Fn(u64, ChatFileUpdate),
    ) {
        if shutdown.is_cancelled() || listener.cancellation.is_cancelled() {
            return;
        }
        let root = scope.roots(projects).ok().flatten().and_then(|roots| {
            let entries = fs::read_dir(&roots.search).ok()?;
            Some((roots, entries))
        });
        let Some((roots, entries)) = root else {
            deliver(listener.id, ChatFileUpdate::Finished(Arc::default()));
            return;
        };
        {
            // Joining a scan and publishing its snapshots are ordered under the same lock.
            let mut state = self.lock();
            if let Some(scan) = state.active.get_mut(&roots) {
                scan.listeners
                    .retain(|listener| !listener.cancellation.is_cancelled());
                if let Some(paths) = &scan.snapshot {
                    deliver(listener.id, ChatFileUpdate::Cached(Arc::clone(paths)));
                } else if !scan.paths.is_empty() {
                    deliver(
                        listener.id,
                        ChatFileUpdate::Batch(Arc::from(scan.paths.as_slice())),
                    );
                }
                scan.listeners.push(listener);
                return;
            }
            let snapshot = state
                .recent
                .iter()
                .position(|(key, _)| *key == roots)
                .and_then(|index| state.recent.remove(index))
                .map(|entry| {
                    let paths = Arc::clone(&entry.1);
                    state.recent.push_front(entry);
                    paths
                });
            if let Some(paths) = &snapshot {
                deliver(listener.id, ChatFileUpdate::Cached(Arc::clone(paths)));
            }
            state.active.insert(
                roots.clone(),
                Scan {
                    listeners: vec![listener],
                    paths: Vec::new(),
                    snapshot,
                },
            );
        }
        let remaining = scan_paths(&roots.directory, entries, shutdown, |batch| {
            let mut state = self.lock();
            let scan = state
                .active
                .get_mut(&roots)
                .unwrap_or_else(|| panic!("File query lost its active scan"));
            if scan.snapshot.is_none() {
                let update = ChatFileUpdate::Batch(Arc::from(batch.as_slice()));
                scan.publish(update, &deliver);
            }
            scan.paths.extend(batch);
        });
        let mut state = self.lock();
        let mut scan = state
            .active
            .remove(&roots)
            .unwrap_or_else(|| panic!("File query lost its completed scan"));
        let Some(remaining) = remaining else {
            return;
        };
        scan.paths.extend(remaining);
        scan.paths
            .sort_unstable_by(|left, right| left.path.cmp(&right.path));
        let paths = Arc::from(std::mem::take(&mut scan.paths));
        state.recent.retain(|(key, _)| *key != roots);
        state.recent.push_front((roots, Arc::clone(&paths)));
        state.recent.truncate(CACHED_SCOPES);
        scan.publish(ChatFileUpdate::Finished(paths), &deliver);
    }

    fn lock(&self) -> MutexGuard<'_, CatalogState> {
        self.0
            .lock()
            .unwrap_or_else(|_| panic!("Chat file catalog lock was poisoned"))
    }
}

impl Scan {
    fn publish(&mut self, update: ChatFileUpdate, deliver: &impl Fn(u64, ChatFileUpdate)) {
        self.listeners
            .retain(|listener| !listener.cancellation.is_cancelled());
        for listener in &self.listeners {
            deliver(listener.id, update.clone());
        }
    }
}

fn scan_paths(
    chat_directory: &Path,
    first_directory: fs::ReadDir,
    shutdown: &CancellationToken,
    mut flush: impl FnMut(Vec<ChatFileCandidate>),
) -> Option<Vec<ChatFileCandidate>> {
    let mut pending = VecDeque::<PathBuf>::new();
    let mut entries = Some(first_directory);
    let mut batch = Vec::new();
    let mut next_batch = Instant::now();
    while let Some(directory) = entries.take().or_else(|| {
        std::iter::from_fn(|| pending.pop_front())
            .find_map(|directory| fs::read_dir(directory).ok())
    }) {
        if shutdown.is_cancelled() {
            return None;
        }
        for entry in directory {
            if shutdown.is_cancelled() {
                return None;
            }
            let Ok(entry) = entry else {
                continue;
            };
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            // Reparse points can lead outside the search root or back into an ancestor.
            if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
                continue;
            }
            let path = entry.path();
            if metadata.is_dir() {
                pending.push_back(path);
            } else if metadata.is_file() {
                let relative = path
                    .strip_prefix(chat_directory)
                    .unwrap_or_else(|_| panic!("Chat file escaped its enumeration root: {path:?}"));
                if let Some(path) = relative.to_str() {
                    let path = path.replace('\\', "/");
                    batch.push(ChatFileCandidate {
                        folded_path: path.to_lowercase().into(),
                        path: path.into(),
                    });
                }
            }
            if !batch.is_empty() && Instant::now() >= next_batch {
                flush(std::mem::take(&mut batch));
                next_batch = Instant::now() + BATCH_INTERVAL;
            }
        }
    }
    Some(batch)
}
