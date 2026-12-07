use super::{SkillsWindow, close, open, window_root};
use agentelier_ui_runtime::brp::{
    BrpEntity, BrpError, Request, register_close_button, register_method, track_named_entities,
};
use bevy::prelude::*;
use bevy_widgetry::window::widgetry_window_target;
use std::path::Path;

const SCOPE: &str = "skills";

pub(super) fn install(app: &mut App) {
    if !app.is_plugin_added::<agentelier_ui_runtime::brp::BrpRegistrationPlugin>() {
        return;
    }
    track_named_entities(
        app,
        SCOPE,
        &[
            ("SkillsWindow", "window.root"),
            ("SkillsScroll", "scroll"),
            ("SkillsResults", "results"),
            ("SkillsEmpty", "empty"),
            ("SkillsError", "error"),
        ],
    );
    app.add_systems(Last, track_window);
    register_method(
        app,
        "skills_open",
        "Open the Skills window. Returns whether a window was created.",
        |In(params): Request, world: &mut World| -> Result<bool, BrpError> {
            params?;
            Ok(open(world))
        },
    );
    register_method(
        app,
        "skills_close",
        "Request closing the Skills window. Returns whether closing was requested.",
        |In(params): Request, world: &mut World| -> Result<bool, BrpError> {
            params?;
            Ok(window_root(world).is_some_and(|root| close(world, root)))
        },
    );
}

pub(super) fn row_address(directory: &Path) -> BrpEntity {
    let name = directory
        .file_name()
        .unwrap_or_else(|| panic!("Skill directory has no name: {}", directory.display()));
    BrpEntity::new(
        SCOPE,
        format!("row/{}", name.as_encoded_bytes().escape_ascii()),
    )
}

fn track_window(roots: Query<Entity, Added<SkillsWindow>>, mut commands: Commands) {
    for root in &roots {
        commands.queue(move |world: &mut World| {
            let native = widgetry_window_target(world, root)
                .unwrap_or_else(|| panic!("Missing native Skills window"));
            world
                .entity_mut(native)
                .insert(BrpEntity::new(SCOPE, "window.native"));
            register_close_button(world, root, SCOPE);
        });
    }
}
