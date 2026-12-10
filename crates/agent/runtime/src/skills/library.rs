use super::{
    BUILTIN_CREATOR_NAME, INSTRUCTIONS_FILE, SkillCatalog, SkillLookupError, read_entry, references,
};
use agentelier_agent_session_store::ReplyArtifactSkillScript;
use serde::Deserialize;
use serde_json::json;
use std::{
    fmt, fs,
    io::{self, Write},
    os::windows::fs::MetadataExt,
    path::{Component, Path, PathBuf},
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
};
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

const REPARSE_POINT: u32 = 0x400;

pub(crate) struct SkillLibrary {
    directory: PathBuf,
    changes: Mutex<()>,
    revision: AtomicU64,
}

pub(crate) struct InstalledSkill {
    pub name: String,
    pub description: String,
    pub directory: PathBuf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SkillDraft {
    name: String,
    description: String,
    instructions: String,
    resources: Vec<SkillResource>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SkillResource {
    path: PathBuf,
    text: String,
}

#[derive(Debug)]
pub(crate) enum SkillChangeError {
    Cancelled,
    Rejected(String),
}

impl fmt::Display for SkillChangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("Skill 操作已取消"),
            Self::Rejected(reason) => f.write_str(reason),
        }
    }
}

impl SkillLibrary {
    pub(crate) fn new(gpt_space: &Path) -> Self {
        Self {
            directory: gpt_space.join("skills"),
            changes: Mutex::new(()),
            revision: AtomicU64::new(0),
        }
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    pub(crate) fn catalog(&self) -> io::Result<SkillCatalog> {
        let _guard = self.lock();
        self.scan()
    }

    pub(crate) fn read_reply_script(
        &self,
        entry: &ReplyArtifactSkillScript,
    ) -> io::Result<Option<String>> {
        let path = Path::new(&entry.path);
        if !valid_resource_path(path) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "Skill {:?} 的脚本必须使用目录内的有效相对路径：{:?}",
                    entry.skill, entry.path
                ),
            ));
        }
        let _guard = self.lock();
        let catalog = self.scan()?;
        let skill = match catalog.resolve(&entry.skill) {
            Ok(skill) => skill,
            Err(SkillLookupError::NotFound)
                if !catalog.entries().iter().any(|candidate| {
                    candidate.name.is_none()
                        && candidate.directory.file_name() == Some(entry.skill.as_ref())
                }) =>
            {
                return Ok(None);
            }
            Err(error) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "无法解析 Skill {:?}：{}",
                        entry.skill,
                        references::lookup_reason(&catalog, &entry.skill, error)
                    ),
                ));
            }
        };
        let read_error = |error: io::Error| {
            io::Error::new(
                error.kind(),
                format!(
                    "无法读取 Skill {:?} 的脚本 {:?}：{error}",
                    entry.skill, entry.path
                ),
            )
        };
        let ancestors: Vec<_> = path.ancestors().collect();
        for relative in ancestors.into_iter().rev() {
            let location = skill.directory.join(relative);
            match fs::symlink_metadata(&location) {
                Ok(metadata) if metadata.file_attributes() & REPARSE_POINT != 0 => {
                    return Err(read_error(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("Skill 脚本路径包含链接或重解析点 {}", location.display()),
                    )));
                }
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(read_error(error)),
            }
        }
        fs::read_to_string(skill.directory.join(path))
            .map(Some)
            .map_err(read_error)
    }

    fn lock(&self) -> MutexGuard<'_, ()> {
        self.changes
            .lock()
            .unwrap_or_else(|_| panic!("Skills directory lock was poisoned"))
    }

    fn scan(&self) -> io::Result<SkillCatalog> {
        SkillCatalog::scan(&self.directory).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!(
                    "无法读取共享 Skills 目录 {}：{error}",
                    self.directory.display()
                ),
            )
        })
    }

    pub(crate) fn import(
        &self,
        source: &Path,
        cancel: &CancellationToken,
    ) -> Result<InstalledSkill, SkillChangeError> {
        ensure_active(cancel)?;
        let source = source
            .canonicalize()
            .map_err(|error| file_error("定位来源目录", source, error))?;
        let staged = self.stage()?;
        let staged_directory = staged
            .path()
            .canonicalize()
            .map_err(|error| file_error("定位临时目录", staged.path(), error))?;
        if staged_directory.starts_with(&source) {
            return Err(SkillChangeError::Rejected(
                "来源目录不能包含应用的临时复制目录".to_owned(),
            ));
        }
        let package = staged_directory.join("package");
        copy_directory(&source, &package, cancel)?;
        self.install(&package, cancel)
    }

    pub(crate) fn create(
        &self,
        draft: SkillDraft,
        cancel: &CancellationToken,
    ) -> Result<InstalledSkill, SkillChangeError> {
        ensure_active(cancel)?;
        if draft.instructions.trim().is_empty() {
            return Err(SkillChangeError::Rejected(
                "Skill 说明正文不能为空".to_owned(),
            ));
        }
        let stage = self.stage()?;
        let package_root = stage
            .path()
            .canonicalize()
            .map_err(|error| file_error("定位临时目录", stage.path(), error))?;
        let package = package_root.join("package");
        let instructions = format!(
            "---\nname: {}\ndescription: {}\n---\n\n{}\n",
            json!(draft.name),
            json!(draft.description),
            draft.instructions.trim_end(),
        );
        write_file(&package.join(INSTRUCTIONS_FILE), &instructions)?;
        for resource in draft.resources {
            ensure_active(cancel)?;
            if !valid_resource_path(&resource.path) {
                return Err(SkillChangeError::Rejected(format!(
                    "配套文件需使用 Skill 目录内的有效相对路径：{}",
                    resource.path.display()
                )));
            }
            write_file(&package.join(resource.path), &resource.text)?;
        }
        self.install(&package, cancel)
    }

    pub(crate) fn delete(
        &self,
        name: &str,
        cancel: &CancellationToken,
    ) -> Result<(), SkillChangeError> {
        ensure_active(cancel)?;
        if name == BUILTIN_CREATOR_NAME {
            return Err(SkillChangeError::Rejected(format!(
                "{name} 是只读的内置 Skill"
            )));
        }
        let guard = self.lock();
        let catalog = self
            .scan()
            .map_err(|error| SkillChangeError::Rejected(error.to_string()))?;
        let mut entries = catalog
            .entries()
            .iter()
            .filter(|entry| entry.name.as_deref() == Some(name));
        let Some(entry) = entries.next() else {
            return Err(SkillChangeError::Rejected(format!(
                "找不到已安装的 Skill {name}"
            )));
        };
        if entries.next().is_some() {
            return Err(SkillChangeError::Rejected(format!(
                "有多个本地 Skill 使用名称 {name}，无法确定删除对象"
            )));
        }
        let source = &entry.directory;
        let metadata = fs::symlink_metadata(source)
            .map_err(|error| file_error("读取安装目录", source, error))?;
        if metadata.file_attributes() & REPARSE_POINT != 0 {
            return Err(SkillChangeError::Rejected(format!(
                "安装目录是链接或重解析点 {}",
                source.display()
            )));
        }
        let stage = self.stage()?;
        let removed = stage.path().join("removed");
        ensure_active(cancel)?;
        fs::rename(source, &removed).map_err(|error| file_error("移除安装目录", source, error))?;
        self.mark_changed();
        drop(guard);
        stage.close().map_err(|error| {
            SkillChangeError::Rejected(format!(
                "已移除 Skill {name}，无法清理配套文件 {}：{error}",
                removed.display()
            ))
        })?;
        Ok(())
    }

    fn stage(&self) -> Result<TempDir, SkillChangeError> {
        let parent = self.directory.parent().unwrap_or_else(|| {
            panic!(
                "Shared Skills path has no parent: {}",
                self.directory.display()
            )
        });
        fs::create_dir_all(parent).map_err(|error| file_error("创建数据目录", parent, error))?;
        tempfile::Builder::new()
            .prefix(".skill-")
            .tempdir_in(parent)
            .map_err(|error| file_error("创建临时目录", parent, error))
    }

    fn install(
        &self,
        package: &Path,
        cancel: &CancellationToken,
    ) -> Result<InstalledSkill, SkillChangeError> {
        let entry = read_entry(package.to_owned());
        if !entry.diagnostics.is_empty() {
            let reason = entry
                .diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("；");
            return Err(SkillChangeError::Rejected(reason));
        }
        let (Some(name), Some(description)) = (entry.name, entry.description) else {
            panic!(
                "Validated Skill package {} has incomplete metadata",
                package.display()
            );
        };
        if name == BUILTIN_CREATOR_NAME {
            return Err(SkillChangeError::Rejected(format!(
                "Skill 名称 {name} 由应用保留"
            )));
        }

        let _guard = self.lock();
        ensure_active(cancel)?;
        let catalog = self
            .scan()
            .map_err(|error| SkillChangeError::Rejected(error.to_string()))?;
        let directory = self.directory.join(&name);
        let destination_exists = directory
            .try_exists()
            .map_err(|error| file_error("检查安装位置", &directory, error))?;
        if destination_exists
            || catalog
                .entries()
                .iter()
                .any(|entry| entry.name.as_deref() == Some(name.as_str()))
        {
            return Err(SkillChangeError::Rejected(format!(
                "Skill 名称 {name} 已被使用"
            )));
        }
        fs::create_dir_all(&self.directory)
            .map_err(|error| file_error("创建 Skills 目录", &self.directory, error))?;
        ensure_active(cancel)?;
        fs::rename(package, &directory)
            .map_err(|error| file_error("安装 Skill", &directory, error))?;
        self.mark_changed();
        Ok(InstalledSkill {
            name,
            description,
            directory,
        })
    }

    fn mark_changed(&self) {
        self.revision
            .try_update(Ordering::Release, Ordering::Relaxed, |value| {
                value.checked_add(1)
            })
            .unwrap_or_else(|_| panic!("Skills directory revision exhausted"));
    }
}

fn copy_directory(
    source: &Path,
    destination: &Path,
    cancel: &CancellationToken,
) -> Result<(), SkillChangeError> {
    ensure_active(cancel)?;
    let entries =
        fs::read_dir(source).map_err(|error| file_error("读取来源目录", source, error))?;
    fs::create_dir(destination).map_err(|error| file_error("创建复制目录", destination, error))?;
    for entry in entries {
        ensure_active(cancel)?;
        let entry = entry.map_err(|error| file_error("读取来源目录项", source, error))?;
        let path = entry.path();
        let metadata = entry
            .metadata()
            .map_err(|error| file_error("读取配套资源属性", &path, error))?;
        if metadata.file_attributes() & REPARSE_POINT != 0 {
            return Err(SkillChangeError::Rejected(format!(
                "不支持链接或重解析点 {}",
                path.display()
            )));
        }
        let target = destination.join(entry.file_name());
        if metadata.is_dir() {
            copy_directory(&path, &target, cancel)?;
        } else if metadata.is_file() {
            fs::copy(&path, &target).map_err(|error| file_error("复制配套文件", &path, error))?;
        } else {
            return Err(SkillChangeError::Rejected(format!(
                "不支持的配套资源类型 {}",
                path.display()
            )));
        }
    }
    Ok(())
}

fn ensure_active(cancel: &CancellationToken) -> Result<(), SkillChangeError> {
    if cancel.is_cancelled() {
        Err(SkillChangeError::Cancelled)
    } else {
        Ok(())
    }
}

fn valid_resource_path(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path.components().all(|component| {
            let Component::Normal(name) = component else {
                return false;
            };
            name.to_str().is_some_and(|name| {
                !name.ends_with([' ', '.'])
                    && !name.contains(['<', '>', ':', '"', '|', '?', '*'])
                    && !name.chars().any(char::is_control)
            })
        })
}

fn write_file(path: &Path, content: &str) -> Result<(), SkillChangeError> {
    let parent = path
        .parent()
        .unwrap_or_else(|| panic!("Staged file {} has no parent", path.display()));
    fs::create_dir_all(parent).map_err(|error| file_error("创建配套文件的目录", parent, error))?;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| file_error("创建文件", path, error))?;
    file.write_all(content.as_bytes())
        .map_err(|error| file_error("写入文件", path, error))
}

fn file_error(action: &str, path: &Path, error: io::Error) -> SkillChangeError {
    SkillChangeError::Rejected(format!("无法{action} {}：{error}", path.display()))
}
