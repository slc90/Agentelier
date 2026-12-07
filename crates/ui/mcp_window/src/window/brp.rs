use super::{McpWindow, ServerCard, close, details, open, window_root};
use agentelier_ui_runtime::brp::{
    BrpEntity, BrpError, Request, register_close_button, register_method, track_named_entities,
};
use bevy::prelude::*;
use bevy_widgetry::window::widgetry_window_target;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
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
        "mcp_card_details",
        "Read the expanded state and selected capability tab for an MCP server card.",
        card_details,
    );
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

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CardParams {
    id: String,
}

#[derive(Serialize, JsonSchema)]
struct CardDetailsView {
    expanded: bool,
    selected_tab: Option<usize>,
}

fn card_details(
    In(params): Request<CardParams>,
    world: &mut World,
) -> Result<Option<CardDetailsView>, BrpError> {
    let id = Uuid::parse_str(&params?.id).map_err(agentelier_ui_runtime::brp::invalid_params)?;
    let entity = world
        .query::<(Entity, &ServerCard)>()
        .iter(world)
        .find(|(_, card)| card.0.id == id)
        .map(|(entity, _)| entity);
    Ok(entity.map(|entity| {
        let (expanded, selected_tab) = details::inspect(world, entity, id);
        CardDetailsView {
            expanded,
            selected_tab,
        }
    }))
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
