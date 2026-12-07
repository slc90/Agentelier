use super::{BUILTIN_CREATOR_NAME, SkillCatalog, read_entry};
use std::{
    fmt, fs, io,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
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

    pub(crate) fn delete(
        &self,
        name: &str,
        confirmation: &str,
        cancel: &CancellationToken,
    ) -> Result<(), SkillChangeError> {
        ensure_active(cancel)?;
        if name == BUILTIN_CREATOR_NAME {
            return Err(SkillChangeError::Rejected(format!(
                "{name} 是只读的内置 Skill"
            )));
        }
        let confirmed = ["确认删除 ", "Confirm delete ", "confirm delete "]
            .into_iter()
            .any(|prefix| {
                confirmation
                    .trim()
                    .strip_prefix(prefix)
                    .is_some_and(|target| target.trim() == name)
            });
        if !confirmed {
            return Err(SkillChangeError::Rejected(format!(
                "请先在聊天中发送「确认删除 {name}」"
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

fn file_error(action: &str, path: &Path, error: io::Error) -> SkillChangeError {
    SkillChangeError::Rejected(format!("无法{action} {}：{error}", path.display()))
}
