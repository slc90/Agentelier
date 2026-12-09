use crate::record_files::RecordFiles;
use agentelier_agent_records::now;
use serde::{Deserialize, Serialize};
use std::{
    cmp::Reverse,
    fmt, fs, io,
    path::{Path, PathBuf},
};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ProjectId(Uuid);

impl fmt::Display for ProjectId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Project {
    pub id: ProjectId,
    pub name: String,
    pub created_at: u64,
    pub default_directory: Option<PathBuf>,
}

impl Project {
    pub fn newest_first(&self) -> Reverse<(u64, ProjectId)> {
        Reverse((self.created_at, self.id))
    }
}

pub struct ProjectStore {
    files: RecordFiles,
}

impl ProjectStore {
    pub fn new(directory: PathBuf) -> Self {
        Self {
            files: RecordFiles(directory),
        }
    }

    pub fn create(&self, name: &str) -> io::Result<Project> {
        let project = Project {
            id: ProjectId(Uuid::now_v7()),
            name: project_name(name)?,
            created_at: now(),
            default_directory: None,
        };
        self.files.create(project.id.0, &project)?;
        Ok(project)
    }

    pub fn list(&self) -> io::Result<Vec<Project>> {
        let mut projects = Vec::new();
        for id in self.files.ids()? {
            projects.push(self.load(ProjectId(id))?);
        }
        projects.sort_unstable_by_key(Project::newest_first);
        Ok(projects)
    }

    pub fn delete(&self, id: ProjectId) -> io::Result<()> {
        self.files.remove(id.0)
    }

    pub fn rename(&self, id: ProjectId, name: &str) -> io::Result<Project> {
        let name = project_name(name)?;
        self.update(id, |project| project.name = name)
    }

    pub fn check_directory(directory: &Path) -> io::Result<()> {
        if !directory.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "请选择工作目录的完整路径",
            ));
        }
        fs::read_dir(directory).map(drop)
    }

    pub fn set_default_directory(
        &self,
        id: ProjectId,
        directory: Option<PathBuf>,
    ) -> io::Result<Project> {
        if let Some(path) = &directory {
            Self::check_directory(path)?;
        }
        self.update(id, |project| project.default_directory = directory)
    }

    fn update(&self, id: ProjectId, edit: impl FnOnce(&mut Project)) -> io::Result<Project> {
        let mut project = self.load(id)?;
        edit(&mut project);
        self.files.replace(id.0, &project)?;
        Ok(project)
    }

    pub fn load(&self, id: ProjectId) -> io::Result<Project> {
        let project: Project = self.files.read(id.0)?;
        if project.id != id || project.name.trim().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("无效的项目记录 {id}"),
            ));
        }
        Ok(project)
    }
}

fn project_name(name: &str) -> io::Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "项目名称不能为空",
        ));
    }
    Ok(name.to_owned())
}
