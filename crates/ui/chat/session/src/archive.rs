pub use agentelier_bridge_connection::{ProjectId, SessionId};
use bevy::prelude::{Entity, Message};

#[derive(Message)]
pub struct ArchiveQuery(pub Entity);

#[derive(Clone, Copy)]
pub enum ArchiveAction {
    Unarchive,
    Delete,
}

#[derive(Message)]
pub struct ArchiveRequest {
    pub window: Entity,
    pub id: SessionId,
    pub action: ArchiveAction,
}

#[derive(Message)]
pub struct ArchiveResult {
    pub window: Entity,
    pub id: SessionId,
    pub result: Result<(), String>,
}

#[derive(Clone, Message)]
pub struct ArchiveList {
    pub window: Entity,
    pub projects: Vec<ArchiveProject>,
    pub sessions: Vec<ArchivedSession>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ArchiveProject {
    pub id: ProjectId,
    pub name: String,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ArchivedSession {
    pub id: SessionId,
    pub project_id: Option<ProjectId>,
    pub title: String,
    pub updated_at: u64,
}

use crate::{History, Projects, Records};
use agentelier_bridge_connection::Session;
use bevy::prelude::{
    App, DetectChanges, IntoScheduleConfigs, Local, MessageReader, MessageWriter, PostUpdate,
    Query, Res, ResMut, SystemSet,
};
use std::sync::Arc;

#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ArchiveSystems {
    Requests,
    Apply,
    Publish,
}

#[derive(Message)]
pub struct ArchiveDeleteRequested {
    pub window: Entity,
    pub id: SessionId,
}

#[derive(Message)]
pub struct ArchiveRestored(pub Arc<Session>);

pub(crate) fn install(app: &mut App) {
    app.add_message::<ArchiveQuery>()
        .add_message::<ArchiveList>()
        .add_message::<ArchiveRequest>()
        .add_message::<ArchiveResult>()
        .add_message::<ArchiveDeleteRequested>()
        .add_message::<ArchiveRestored>()
        .configure_sets(
            PostUpdate,
            (
                ArchiveSystems::Requests,
                ArchiveSystems::Apply,
                ArchiveSystems::Publish,
            )
                .chain(),
        )
        .add_systems(
            PostUpdate,
            (
                handle_requests.in_set(ArchiveSystems::Requests),
                publish.in_set(ArchiveSystems::Publish),
            ),
        );
}

fn handle_requests(
    mut requests: MessageReader<ArchiveRequest>,
    mut results: MessageWriter<ArchiveResult>,
    records: Res<Records>,
    mut history: ResMut<History>,
    mut deletes: MessageWriter<ArchiveDeleteRequested>,
    mut restored: MessageWriter<ArchiveRestored>,
) {
    for request in requests.read() {
        let id = request.id;
        let result = match request.action {
            ArchiveAction::Delete => {
                deletes.write(ArchiveDeleteRequested {
                    window: request.window,
                    id,
                });
                continue;
            }
            ArchiveAction::Unarchive => match records.sessions().set_archived(id, false) {
                Ok(session) => {
                    history.record((&session).into());
                    restored.write(ArchiveRestored(Arc::new(session)));
                    tracing::info!(session = %id, "已取消会话归档");
                    Ok(())
                }
                Err(reason) => {
                    tracing::error!(session = %id, error = %reason, "取消会话归档失败");
                    Err(format!("无法取消会话归档：{reason}"))
                }
            },
        };
        results.write(ArchiveResult {
            window: request.window,
            id,
            result,
        });
    }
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
        .entries()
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
        .entries()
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
