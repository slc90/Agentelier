use super::{NewChat, Projects, create};
use crate::history::{CollapsedGroups, Group, GroupContent};
use agentelier_ui_runtime::brp::{
    BrpEntity, BrpError, BrpRegistrationPlugin, Request, register_close_button, register_method,
    track_named_entities,
};
use bevy::prelude::*;
use bevy_widgetry::window::widgetry_window_target;
use schemars::JsonSchema;
use serde::Serialize;
use std::path::PathBuf;

const DIALOG: &str = "project.create";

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
    track_named_entities(
        app,
        DIALOG,
        &[
            ("ProjectCreateDialog", "window.root"),
            ("ProjectName", "name"),
            ("ProjectCreateConfirm", "confirm"),
            ("ProjectCreateCancel", "cancel"),
            ("ProjectCreateFeedback", "feedback"),
        ],
    );
    app.add_observer(track_project)
        .add_observer(track_new_chat)
        .add_observer(track_sessions)
        .add_systems(Last, track_dialog);
    register_method(
        app,
        "chat_projects",
        "List projects in sidebar order with their directories and expansion state.",
        list,
    );
    register_method(
        app,
        "project_open_create",
        "Open the project creation dialog.",
        open,
    );
    register_method(
        app,
        "project_confirm_create",
        "Create a project using the open dialog's name. Returns whether it was saved.",
        confirm,
    );
    register_method(
        app,
        "project_cancel_create",
        "Discard the open project name and close the dialog.",
        cancel,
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

fn track_dialog(roots: Query<Entity, Added<create::ProjectDialog>>, mut commands: Commands) {
    for root in &roots {
        commands.queue(move |world: &mut World| {
            let native = widgetry_window_target(world, root)
                .unwrap_or_else(|| panic!("Missing project dialog window"));
            world
                .entity_mut(native)
                .insert(BrpEntity::new(DIALOG, "window.native"));
            register_close_button(world, root, DIALOG);
        });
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
}

fn list(
    In(params): Request,
    projects: Res<Projects>,
    groups: Res<CollapsedGroups>,
) -> Result<ProjectList, BrpError> {
    params?;
    Ok(ProjectList {
        expanded: groups.expanded(Group::Projects),
        projects: projects
            .entries
            .iter()
            .map(|p| ProjectView {
                id: p.id.to_string(),
                name: p.name.clone(),
                created_at: p.created_at,
                default_directory: p.default_directory.clone(),
                expanded: groups.expanded(Group::Project(p.id)),
            })
            .collect(),
    })
}

fn open(In(params): Request, world: &mut World) -> Result<bool, BrpError> {
    params?;
    Ok(create::open(world))
}

fn confirm(In(params): Request, world: &mut World) -> Result<bool, BrpError> {
    params?;
    Ok(create::confirm(world))
}

fn cancel(In(params): Request, world: &mut World) -> Result<bool, BrpError> {
    params?;
    Ok(create::cancel(world))
}
