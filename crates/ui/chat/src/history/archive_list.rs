use super::History;
use crate::projects::Projects;
use agentelier_ui_runtime::archive::{ArchiveList, ArchiveProject, ArchiveQuery, ArchivedSession};
use bevy::prelude::*;

pub(super) fn install(app: &mut App) {
    app.add_message::<ArchiveQuery>()
        .add_message::<ArchiveList>()
        .add_systems(PostUpdate, publish);
}

fn publish(
    mut queries: MessageReader<ArchiveQuery>,
    mut lists: MessageWriter<ArchiveList>,
    mut subscriber: Local<Option<Entity>>,
    entities: Query<()>,
    projects: Res<Projects>,
    history: Res<History>,
) {
    let request = queries.read().last();
    if let Some(request) = request {
        *subscriber = Some(request.0);
    }
    let Some(window) = *subscriber else { return };
    if !entities.contains(window) {
        *subscriber = None;
        return;
    }
    if request.is_none() && !history.is_changed() && !projects.is_changed() {
        return;
    }
    let sessions = history
        .entries
        .iter()
        .filter(|entry| entry.archived)
        .map(|entry| ArchivedSession {
            id: entry.id,
            project_id: entry.project_id,
            title: entry.title.clone(),
            updated_at: entry.updated_at,
        })
        .collect();
    let projects = projects
        .entries
        .iter()
        .map(|project| ArchiveProject {
            id: project.id,
            name: project.name.clone(),
        })
        .collect();
    lists.write(ArchiveList {
        window,
        projects,
        sessions,
    });
}
