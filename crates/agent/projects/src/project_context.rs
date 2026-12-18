use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    fmt,
    fmt::Write as _,
    fs, io,
    io::Read as _,
    path::{self, Path, PathBuf},
};

const INSTRUCTION_BYTES: usize = 32 * 1024;

struct DiscoveredInstructions {
    directory: Option<PathBuf>,
    project_root: Option<PathBuf>,
    sources: Vec<InstructionSource>,
}

struct InstructionSource {
    path: PathBuf,
    scope: PathBuf,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProjectInstructions {
    directory: Option<PathBuf>,
    project_root: Option<PathBuf>,
    sources: Vec<LoadedInstruction>,
    model_text: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct LoadedInstruction {
    path: PathBuf,
    scope: PathBuf,
    body: String,
    truncated: bool,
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
    fn find(directory: Option<&Path>) -> Result<Self, InstructionLoadError> {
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
}

impl ProjectInstructions {
    pub fn load(directory: Option<&Path>) -> Result<Self, InstructionLoadError> {
        let DiscoveredInstructions {
            directory,
            project_root,
            sources,
        } = DiscoveredInstructions::find(directory)?;
        let mut remaining = INSTRUCTION_BYTES;
        let mut loaded = Vec::new();
        for InstructionSource { path, scope } in sources {
            if remaining == 0 {
                break;
            }
            let (body, truncated) =
                read_instruction(&path, &mut remaining).map_err(|reason| at(&path, reason))?;
            loaded.push(LoadedInstruction {
                path,
                scope,
                body,
                truncated,
            });
        }
        let model_text = directory
            .as_deref()
            .and_then(|directory| compose_text(directory, project_root.as_deref(), &loaded));
        Ok(Self {
            directory,
            project_root,
            sources: loaded,
            model_text,
        })
    }

    pub fn model_text(&self) -> Option<Cow<'_, str>> {
        if let Some(text) = &self.model_text {
            return Some(Cow::Borrowed(text));
        }
        let directory = self.directory.as_deref()?;
        Some(Cow::Owned(format!(
            "Working directory: {}",
            directory.display()
        )))
    }
}

fn read_instruction(path: &Path, remaining: &mut usize) -> io::Result<(String, bool)> {
    let mut file = fs::File::open(path)?;
    let mut prefix = Vec::new();
    (&mut file)
        .take(*remaining as u64)
        .read_to_end(&mut prefix)?;
    *remaining -= prefix.len();
    let valid_end = match str::from_utf8(&prefix) {
        Ok(_) => prefix.len(),
        Err(error) if *remaining == 0 && error.error_len().is_none() => error.valid_up_to(),
        Err(error) => return Err(io::Error::new(io::ErrorKind::InvalidData, error)),
    };
    let truncated = *remaining == 0 && validate_tail(&mut file, &prefix[valid_end..])?;
    let body = str::from_utf8(&prefix[..valid_end])
        .unwrap_or_else(|error| panic!("Validated instruction prefix is invalid: {error}"));
    Ok((
        body.strip_prefix('\u{feff}').unwrap_or(body).to_owned(),
        truncated,
    ))
}

fn validate_tail(file: &mut fs::File, partial_character: &[u8]) -> io::Result<bool> {
    // A truncated source must still be valid UTF-8. Keep only a partial character between reads.
    let mut buffer = [0; 8 * 1024];
    let mut pending = partial_character.len();
    buffer[..pending].copy_from_slice(partial_character);
    let mut truncated = false;
    loop {
        let bytes = match file.read(&mut buffer[pending..]) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        let end = pending + bytes;
        match str::from_utf8(&buffer[..end]) {
            Ok(_) if bytes == 0 => return Ok(truncated),
            Ok(_) => pending = 0,
            Err(error) if bytes != 0 && error.error_len().is_none() => {
                pending = end - error.valid_up_to();
                buffer.copy_within(error.valid_up_to()..end, 0);
            }
            Err(error) => return Err(io::Error::new(io::ErrorKind::InvalidData, error)),
        }
        truncated = true;
    }
}

fn compose_text(
    directory: &Path,
    project_root: Option<&Path>,
    sources: &[LoadedInstruction],
) -> Option<String> {
    if sources.iter().all(|source| source.body.is_empty()) {
        return None;
    }
    let mut text = format!(
        "Project instructions for working directory: {}\n",
        directory.display()
    );
    match project_root {
        Some(root) => writeln!(text, "Project root: {}", root.display()),
        None => writeln!(text, "Discovery scope: {}", directory.display()),
    }
    .unwrap_or_else(|error| panic!("Cannot format project instruction scope: {error}"));
    for source in sources {
        writeln!(
            text,
            "\nSource: {}\nApplies to: {} and its descendants{}\n",
            source.path.display(),
            source.scope.display(),
            if source.truncated {
                "\nSource truncated at the project instruction byte limit."
            } else {
                ""
            },
        )
        .unwrap_or_else(|error| panic!("Cannot format project instruction source: {error}"));
        text.push_str(&source.body);
        text.push('\n');
    }
    Some(text)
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
