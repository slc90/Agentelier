use super::NewChat;
use agentelier_ui_chat_activity::Unread;
use agentelier_ui_chat_session::{History, Projects};
use agentelier_ui_navigation_sidebar::{CollapsedGroups, Group, GroupContent};
use agentelier_ui_runtime::brp::{
    BrpEntity, BrpError, BrpRegistrationPlugin, Request, register_method, track_named_entities,
};
use bevy::prelude::*;
use schemars::JsonSchema;
use serde::Serialize;
use std::path::PathBuf;

pub(super) fn install(app: &mut App) {
    if !app.is_plugin_added::<BrpRegistrationPlugin>() {
        return;
    }
    track_named_entities(
        app,
        "chat",
        &[
            ("ChatNavigation", "navigation"),
            ("ProjectsToggle", "projects.toggle"),
            ("ProjectList", "projects.list"),
            ("ProjectListError", "projects.error"),
            ("ProjectCreate", "projects.create"),
        ],
    );
    app.add_observer(track_project)
        .add_observer(track_new_chat)
        .add_observer(track_sessions);
    register_method(
        app,
        "chat_projects",
        "List projects in sidebar order with their directories and expansion state.",
        list,
    );
}

fn track_project(event: On<Insert<Group>>, groups: Query<&Group>, mut commands: Commands) {
    if let Ok(Group::Project(id)) = groups.get(event.entity) {
        commands
            .entity(event.entity)
            .insert(BrpEntity::new("chat", format!("project/{id}")));
    }
}

fn track_new_chat(event: On<Insert<NewChat>>, buttons: Query<&NewChat>, mut commands: Commands) {
    let id = buttons
        .get(event.entity)
        .unwrap_or_else(|reason| panic!("Missing project chat button: {reason}"))
        .0;
    commands
        .entity(event.entity)
        .insert(BrpEntity::new("chat", format!("project/{id}/new")));
}

fn track_sessions(
    event: On<Insert<GroupContent>>,
    contents: Query<&GroupContent>,
    mut commands: Commands,
) {
    if let Ok(GroupContent(Group::Project(id))) = contents.get(event.entity) {
        commands
            .entity(event.entity)
            .insert(BrpEntity::new("chat", format!("project/{id}/sessions")));
    }
}

#[derive(Serialize, JsonSchema)]
struct ProjectList {
    expanded: bool,
    projects: Vec<ProjectView>,
}

#[derive(Serialize, JsonSchema)]
struct ProjectView {
    id: String,
    name: String,
    created_at: u64,
    default_directory: Option<PathBuf>,
    expanded: bool,
    unread: bool,
}

fn list(
    In(params): Request,
    projects: Res<Projects>,
    groups: Res<CollapsedGroups>,
    history: Res<History>,
    unread: Res<Unread>,
) -> Result<ProjectList, BrpError> {
    params?;
    Ok(ProjectList {
        expanded: groups.expanded(Group::Projects),
        projects: projects
            .entries()
            .iter()
            .map(|p| ProjectView {
                id: p.id.to_string(),
                name: p.name.clone(),
                created_at: p.created_at,
                default_directory: p.default_directory.clone(),
                expanded: groups.expanded(Group::Project(p.id)),
                unread: history.project_unread(p.id, &unread),
            })
            .collect(),
    })
}
