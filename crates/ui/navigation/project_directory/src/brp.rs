use crate::dialog::DirectoryDialog;
use agentelier_bridge_connection::ProjectId;
use agentelier_ui_runtime::brp::{
    BrpEntity, BrpError, BrpRegistrationPlugin, Request, register_close_button, register_method,
    track_file_picker, track_named_entities,
};
use bevy::prelude::*;
use bevy_widgetry::window::widgetry_window_target;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const DIALOG: &str = "project.directory";

pub(crate) fn install(app: &mut App) {
    if !app.is_plugin_added::<BrpRegistrationPlugin>() {
        return;
    }
    track_named_entities(
        app,
        DIALOG,
        &[
            ("ProjectDirectoryDialog", "window.root"),
            ("ProjectDirectoryPath", "path"),
            ("ProjectDirectoryBrowse", "browse"),
            ("ProjectDirectoryClear", "clear"),
            ("ProjectDirectorySave", "save"),
            ("ProjectDirectoryCancel", "cancel"),
            ("ProjectDirectoryFeedback", "feedback"),
        ],
    );
    track_file_picker(app, "project.directory.picker", "ProjectDirectoryPicker");
    app.add_systems(Last, track_dialog);
    register_method(
        app,
        "project_open_directory",
        "Edit a project's default working directory.",
        open,
    );
    register_method(
        app,
        "project_directory_state",
        "Read the pending project directory and picker state.",
        state,
    );
    register_method(
        app,
        "project_browse_directory",
        "Open the folder picker from the directory settings.",
        action(crate::dialog::browse),
    );
    register_method(
        app,
        "project_clear_directory",
        "Clear the pending project directory.",
        action(crate::dialog::clear),
    );
    register_method(
        app,
        "project_save_directory",
        "Save the pending project directory.",
        action(crate::dialog::save),
    );
    register_method(
        app,
        "project_cancel_directory",
        "Discard the pending directory and close settings.",
        action(crate::dialog::cancel),
    );
}

fn track_dialog(roots: Query<Entity, Added<DirectoryDialog>>, mut commands: Commands) {
    for root in &roots {
        commands.queue(move |world: &mut World| {
            let native = widgetry_window_target(world, root)
                .unwrap_or_else(|| panic!("Missing project directory settings window"));
            world
                .entity_mut(native)
                .insert(BrpEntity::new(DIALOG, "window.native"));
            register_close_button(world, root, DIALOG);
        });
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ProjectParams {
    #[schemars(with = "String")]
    project_id: ProjectId,
}

fn open(In(params): Request<ProjectParams>, world: &mut World) -> Result<bool, BrpError> {
    Ok(crate::dialog::open(world, params?.project_id))
}

#[derive(Serialize, JsonSchema)]
struct DirectoryState {
    project_id: String,
    pending: Option<PathBuf>,
    picking: bool,
    feedback: String,
}

fn state(
    In(params): Request,
    dialogs: Query<&DirectoryDialog>,
) -> Result<Option<DirectoryState>, BrpError> {
    params?;
    Ok(dialogs.single().ok().map(|dialog| DirectoryState {
        project_id: dialog.project_id.to_string(),
        pending: dialog.pending.clone(),
        picking: dialog.picker.is_some(),
        feedback: dialog.feedback.clone(),
    }))
}

fn action(run: fn(&mut World) -> bool) -> impl Fn(Request, &mut World) -> Result<bool, BrpError> {
    move |In(params), world| {
        params?;
        Ok(run(world))
    }
}
