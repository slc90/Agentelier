use super::{DeleteDialog, cancel, confirm, from_sidebar};
use agentelier_bridge_connection::SessionId;
use agentelier_ui_runtime::brp::{
    BrpEntity, BrpRegistrationPlugin, Request, register_close_button, register_method,
    track_named_entities,
};
use bevy::prelude::*;
use bevy_widgetry::window::widgetry_window_target;
use schemars::JsonSchema;
use serde::Deserialize;

const SCOPE: &str = "chat.delete";

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SessionParams {
    #[schemars(with = "String")]
    id: SessionId,
}

pub(super) fn install(app: &mut App) {
    if !app.is_plugin_added::<BrpRegistrationPlugin>() {
        return;
    }
    track_named_entities(
        app,
        SCOPE,
        &[
            ("DeleteDialog", "window.root"),
            ("DeletePrompt", "prompt"),
            ("DeleteCancel", "cancel"),
            ("DeleteConfirm", "confirm"),
            ("DeleteFeedback", "feedback"),
        ],
    );
    app.add_systems(Last, track_dialog);
    register_method(
        app,
        "chat_open_delete",
        "Open permanent deletion confirmation for a sidebar session.",
        |In(params): Request<SessionParams>, world: &mut World| Ok(from_sidebar(world, params?.id)),
    );
    register_method(
        app,
        "chat_confirm_delete",
        "Permanently delete the target of the open confirmation.",
        |In(params): Request, world: &mut World| {
            params?;
            Ok(confirm(world))
        },
    );
    register_method(
        app,
        "chat_cancel_delete",
        "Close the deletion confirmation and keep the target.",
        |In(params): Request, world: &mut World| {
            params?;
            Ok(cancel(world))
        },
    );
}

fn track_dialog(roots: Query<Entity, Added<DeleteDialog>>, mut commands: Commands) {
    for root in &roots {
        commands.queue(move |world: &mut World| {
            let native = widgetry_window_target(world, root)
                .unwrap_or_else(|| panic!("Missing delete confirmation window"));
            world
                .entity_mut(native)
                .insert(BrpEntity::new(SCOPE, "window.native"));
            register_close_button(world, root, SCOPE);
        });
    }
}
