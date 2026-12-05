use crate::Records;
use agentelier_bridge_connection::{Project, ProjectId};
use bevy::prelude::*;
use std::{io, path::PathBuf};
use tracing::error;

#[derive(Default, Resource)]
pub struct Projects {
    entries: Vec<Project>,
    load_error: Option<String>,
}

impl Projects {
    pub fn entries(&self) -> &[Project] {
        &self.entries
    }

    pub fn load_error(&self) -> Option<&str> {
        self.load_error.as_deref()
    }

    pub fn get(&self, id: ProjectId) -> Option<&Project> {
        self.entries.iter().find(|project| project.id == id)
    }

    fn replace(&mut self, project: Project) {
        let entry = self
            .entries
            .iter_mut()
            .find(|entry| entry.id == project.id)
            .unwrap_or_else(|| panic!("Missing updated project {}", project.id));
        *entry = project;
    }

    fn insert(&mut self, project: Project) {
        let position = self
            .entries
            .partition_point(|p| p.newest_first() < project.newest_first());
        self.entries.insert(position, project);
    }
}

pub fn get(world: &World, id: ProjectId) -> Option<&Project> {
    world.resource::<Projects>().get(id)
}

pub fn create(world: &mut World, name: &str) -> std::io::Result<()> {
    let project = world.resource::<Records>().projects().create(name)?;
    tracing::info!(project_id = %project.id, "已创建项目");
    world.resource_mut::<Projects>().insert(project);
    Ok(())
}

pub fn rename(world: &mut World, id: ProjectId, name: &str) -> std::io::Result<()> {
    let project = world.resource::<Records>().projects().rename(id, name)?;
    tracing::info!(project_id = %id, "已保存项目名称");
    world.resource_mut::<Projects>().replace(project);
    Ok(())
}

pub fn set_default_directory(
    world: &mut World,
    id: ProjectId,
    directory: Option<PathBuf>,
) -> io::Result<()> {
    let project = world
        .resource::<Records>()
        .projects()
        .set_default_directory(id, directory)?;
    world.resource_mut::<Projects>().replace(project);
    Ok(())
}

pub fn delete(world: &mut World, id: ProjectId) -> io::Result<()> {
    if let Err(error) = world.resource::<Records>().projects().delete(id)
        && error.kind() != io::ErrorKind::NotFound
    {
        return Err(error);
    }
    world
        .resource_mut::<Projects>()
        .entries
        .retain(|project| project.id != id);
    Ok(())
}

pub(crate) fn load(records: Res<Records>, mut projects: ResMut<Projects>) {
    match records.projects().list() {
        Ok(entries) => projects.entries = entries,
        Err(reason) => {
            error!(error = %reason, "读取项目列表失败");
            projects.load_error = Some(format!("无法读取项目列表：{reason}"));
        }
    }
}
