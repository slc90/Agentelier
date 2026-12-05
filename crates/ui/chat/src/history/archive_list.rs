use super::History;
use crate::{Chat, Records, projects::Projects};
use agentelier_ui_agent_host::archive::{
    ArchiveAction, ArchiveList, ArchiveProject, ArchiveQuery, ArchiveRequest, ArchiveResult,
    ArchivedSession,
};
use bevy::prelude::*;

pub(super) fn install(app: &mut App) {
    app.add_message::<ArchiveQuery>()
        .add_message::<ArchiveList>()
        .add_message::<ArchiveRequest>()
        .add_message::<ArchiveResult>()
        .add_systems(PostUpdate, (handle_requests, publish).chain());
}

fn handle_requests(
    mut requests: MessageReader<ArchiveRequest>,
    mut results: MessageWriter<ArchiveResult>,
    records: Res<Records>,
    mut history: ResMut<History>,
    mut chat: ResMut<Chat>,
    mut commands: Commands,
) {
    for request in requests.read() {
        let id = request.id;
        let result = match request.action {
            ArchiveAction::Delete => {
                let root = request.window;
                commands.queue(move |world: &mut World| {
                    let result = bevy_widgetry::window::widgetry_window_target(world, root)
                        .ok_or_else(|| "归档管理窗口已关闭。".to_owned())
                        .and_then(|parent| {
                            crate::delete_dialog::open(
                                world,
                                crate::row_menu::Target::Session(id),
                                parent,
                            )
                        });
                    world.write_message(ArchiveResult {
                        window: root,
                        id,
                        result,
                    });
                });
                continue;
            }
            ArchiveAction::Unarchive => match records.sessions.set_archived(id, false) {
                Ok(session) => {
                    history.record((&session).into());
                    super::refresh_cached(chat.reborrow(), session.into());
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
