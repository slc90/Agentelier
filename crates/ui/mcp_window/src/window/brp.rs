use super::{McpWindow, close, open, window_root};
use agentelier_ui_runtime::brp::{
    BrpEntity, BrpError, Request, register_close_button, register_method, track_named_entities,
};
use bevy::prelude::*;
use bevy_widgetry::window::widgetry_window_target;
use uuid::Uuid;

const SCOPE: &str = "mcp";

pub(super) fn install(app: &mut App) {
    if !app.is_plugin_added::<agentelier_ui_runtime::brp::BrpRegistrationPlugin>() {
        return;
    }
    track_named_entities(
        app,
        SCOPE,
        &[
            ("McpWindow", "window.root"),
            ("McpScroll", "scroll"),
            ("McpServerList", "servers"),
            ("McpEmpty", "empty"),
            ("McpError", "error"),
        ],
    );
    app.add_systems(Last, track_window);
    register_method(
        app,
        "mcp_open",
        "Open the MCP window.",
        |In(params): Request, world: &mut World| -> Result<bool, BrpError> {
            params?;
            Ok(open(world))
        },
    );
    register_method(
        app,
        "mcp_close",
        "Request closing the MCP window.",
        |In(params): Request, world: &mut World| -> Result<bool, BrpError> {
            params?;
            Ok(window_root(world).is_some_and(|root| close(world, root)))
        },
    );
}

pub(super) fn card_address(id: Uuid) -> BrpEntity {
    BrpEntity::new(SCOPE, format!("server/{id}"))
}

fn track_window(roots: Query<Entity, Added<McpWindow>>, mut commands: Commands) {
    for root in &roots {
        commands.queue(move |world: &mut World| {
            let native = widgetry_window_target(world, root)
                .unwrap_or_else(|| panic!("Missing native MCP window"));
            world
                .entity_mut(native)
                .insert(BrpEntity::new(SCOPE, "window.native"));
            register_close_button(world, root, SCOPE);
        });
    }
}
