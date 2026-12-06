use std::{
    fmt, fs, io,
    path::{self, Path, PathBuf},
};

pub struct DiscoveredInstructions {
    directory: Option<PathBuf>,
    project_root: Option<PathBuf>,
    sources: Vec<InstructionSource>,
}

pub struct InstructionSource {
    pub path: PathBuf,
    pub scope: PathBuf,
}

#[derive(Debug)]
pub struct InstructionLoadError {
    path: PathBuf,
    reason: io::Error,
}

impl fmt::Display for InstructionLoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "项目指令加载失败（{}）：{}",
            self.path.display(),
            self.reason
        )
    }
}

impl std::error::Error for InstructionLoadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.reason)
    }
}

impl DiscoveredInstructions {
    pub fn find(directory: Option<&Path>) -> Result<Self, InstructionLoadError> {
        let Some(directory) = directory else {
            return Ok(Self {
                directory: None,
                project_root: None,
                sources: Vec::new(),
            });
        };
        let directory = path::absolute(directory).map_err(|reason| at(directory, reason))?;
        let mut scopes = Vec::new();
        let mut project_root = None;
        for scope in directory.ancestors() {
            fs::read_dir(scope).map_err(|reason| at(scope, reason))?;
            scopes.push(scope);
            if is_marker(&scope.join(".git"), |entry| {
                entry.is_file() || entry.is_dir()
            })? {
                project_root = Some(scope.to_owned());
                break;
            }
        }
        if project_root.is_none() {
            scopes.truncate(1);
        }
        let mut sources = Vec::new();
        for scope in scopes.into_iter().rev() {
            let path = scope.join("AGENTS.md");
            if is_marker(&path, fs::Metadata::is_file)? {
                sources.push(InstructionSource {
                    path,
                    scope: scope.to_owned(),
                });
            }
        }
        Ok(Self {
            directory: Some(directory),
            project_root,
            sources,
        })
    }

    pub fn directory(&self) -> Option<&Path> {
        self.directory.as_deref()
    }

    pub fn project_root(&self) -> Option<&Path> {
        self.project_root.as_deref()
    }

    pub fn sources(&self) -> &[InstructionSource] {
        &self.sources
    }
}

fn is_marker(
    path: &Path,
    matches: impl FnOnce(&fs::Metadata) -> bool,
) -> Result<bool, InstructionLoadError> {
    match fs::metadata(path) {
        Ok(entry) => Ok(matches(&entry)),
        Err(reason) if reason.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(reason) => Err(at(path, reason)),
    }
}

fn at(path: &Path, reason: io::Error) -> InstructionLoadError {
    InstructionLoadError {
        path: path.to_owned(),
        reason,
    }
}
