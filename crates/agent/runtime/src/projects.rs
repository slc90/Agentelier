use crate::record_files::{RecordFiles, now};
use serde::{Deserialize, Serialize};
use std::{cmp::Reverse, fmt, io, path::PathBuf};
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
        let name = name.trim();
        if name.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "项目名称不能为空",
            ));
        }
        let project = Project {
            id: ProjectId(Uuid::now_v7()),
            name: name.to_owned(),
            created_at: now(),
            default_directory: None,
        };
        self.files.create(project.id.0, &project)?;
        Ok(project)
    }

    pub fn list(&self) -> io::Result<Vec<Project>> {
        let mut projects = Vec::new();
        for id in self.files.ids()? {
            let project: Project = self.files.read(id)?;
            if project.id.0 != id || project.name.trim().is_empty() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("无效的项目记录 {id}"),
                ));
            }
            projects.push(project);
        }
        projects.sort_unstable_by_key(Project::newest_first);
        Ok(projects)
    }
}
