use crate::dialog::{NameDialog, active_dialog, cancel, confirm, open};
use agentelier_bridge_connection::{ProjectId, SessionId};
use agentelier_ui_chat_session::NameRequest;
use agentelier_ui_runtime::brp::{
    BrpEntity, BrpError, BrpRegistrationPlugin, Request, register_close_button, register_method,
    track_named_entities,
};
use bevy::prelude::*;
use bevy_widgetry::window::widgetry_window_target;
use schemars::JsonSchema;
use serde::Deserialize;

const CREATE: &str = "project.create";
const RENAME: &str = "project.rename";
const SESSION: &str = "session.rename";

fn scope(mode: NameRequest) -> &'static str {
    match mode {
        NameRequest::CreateProject => CREATE,
        NameRequest::RenameProject(_) => RENAME,
        NameRequest::RenameSession(_) => SESSION,
    }
}

pub(crate) fn install(app: &mut App) {
    if !app.is_plugin_added::<BrpRegistrationPlugin>() {
        return;
    }
    track_named_entities(
        app,
        CREATE,
        &[
            ("ProjectCreateDialog", "window.root"),
            ("ProjectName", "name"),
            ("ProjectCreateConfirm", "confirm"),
            ("ProjectCreateCancel", "cancel"),
            ("ProjectCreateFeedback", "feedback"),
        ],
    );
    track_named_entities(
        app,
        RENAME,
        &[
            ("ProjectRenameDialog", "window.root"),
            ("ProjectRenameName", "name"),
            ("ProjectRenameConfirm", "confirm"),
            ("ProjectRenameCancel", "cancel"),
            ("ProjectRenameFeedback", "feedback"),
        ],
    );
    track_named_entities(
        app,
        SESSION,
        &[
            ("SessionRenameDialog", "window.root"),
            ("SessionRenameName", "name"),
            ("SessionRenameConfirm", "confirm"),
            ("SessionRenameCancel", "cancel"),
            ("SessionRenameFeedback", "feedback"),
        ],
    );
    app.add_systems(Last, track_dialog);
    register_method(
        app,
        "project_open_create",
        "Open the project creation dialog.",
        open_create,
    );
    register_method(
        app,
        "project_confirm_create",
        "Create a project using the open dialog's name. Returns whether it was saved.",
        action(CREATE, confirm),
    );
    register_method(
        app,
        "project_cancel_create",
        "Discard the open project name and close the dialog.",
        action(CREATE, cancel),
    );
    register_method(
        app,
        "project_open_rename",
        "Edit the current name of the specified project.",
        open_rename,
    );
    register_method(
        app,
        "project_confirm_rename",
        "Save the edited project name.",
        action(RENAME, confirm),
    );
    register_method(
        app,
        "project_cancel_rename",
        "Discard the edited name and close the rename dialog.",
        action(RENAME, cancel),
    );
    register_method(
        app,
        "session_open_rename",
        "Edit the current name of the specified session.",
        open_session,
    );
    register_method(
        app,
        "session_confirm_rename",
        "Save the edited session name.",
        action(SESSION, confirm),
    );
    register_method(
        app,
        "session_cancel_rename",
        "Discard the edited name and close the rename dialog.",
        action(SESSION, cancel),
    );
}

fn track_dialog(roots: Query<(Entity, &NameDialog), Added<NameDialog>>, mut commands: Commands) {
    for (root, dialog) in &roots {
        let scope = scope(dialog.0);
        commands.queue(move |world: &mut World| {
            let native = widgetry_window_target(world, root)
                .unwrap_or_else(|| panic!("Missing name dialog window"));
            world
                .entity_mut(native)
                .insert(BrpEntity::new(scope, "window.native"));
            register_close_button(world, root, scope);
        });
    }
}

fn open_create(In(params): Request, world: &mut World) -> Result<bool, BrpError> {
    params?;
    Ok(open(world, NameRequest::CreateProject))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ProjectParams {
    #[schemars(with = "String")]
    project_id: ProjectId,
}

fn open_rename(In(params): Request<ProjectParams>, world: &mut World) -> Result<bool, BrpError> {
    Ok(open(world, NameRequest::RenameProject(params?.project_id)))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SessionParams {
    #[schemars(with = "String")]
    session_id: SessionId,
}

fn open_session(In(params): Request<SessionParams>, world: &mut World) -> Result<bool, BrpError> {
    Ok(open(world, NameRequest::RenameSession(params?.session_id)))
}

fn action(
    expected_scope: &'static str,
    apply: fn(&mut World) -> bool,
) -> impl Fn(Request, &mut World) -> Result<bool, BrpError> {
    move |In(params), world| {
        params?;
        Ok(
            active_dialog(world).is_some_and(|(_, dialog)| scope(dialog) == expected_scope)
                && apply(world),
        )
    }
}
