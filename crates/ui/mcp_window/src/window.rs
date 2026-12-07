use crate::OpenMcp;
use agentelier_bridge_connection::{McpCatalog, McpConnection, McpDirectory, McpServer};
use agentelier_ui_agent_host::{AgentHost, AgentHostSystems};
use agentelier_ui_runtime::window::{
    FIXED_WINDOW_CONTROLS, FinishWindowClosing, WindowClosePhase, fixed_window,
};
use agentelier_ui_theme::DIVIDER;
use bevy::{
    prelude::*,
    text::{FontWeight, LineBreak},
    window::{CursorSystems, MonitorSelection, WindowCloseRequested, WindowPosition},
    winit::WINIT_WINDOWS,
};
use bevy_widgetry::{
    scene::spawn_scene,
    scroll_area::WidgetryScrollArea,
    text::WidgetryText,
    window::{
        WidgetryWindowBackground, WidgetryWindowTitle, owned_widgetry_window,
        widgetry_window_target,
    },
};
use std::{collections::HashMap, sync::Arc};
use uuid::Uuid;

#[cfg(feature = "brp")]
mod brp;
mod details;

const WINDOW_SIZE: (u32, u32) = (760, 520);
const PADDING: f32 = 20.0;
const CARD_GAP: f32 = 16.0;
const CARD_PADDING: f32 = 12.0;
const TITLE_GAP: f32 = 4.0;
const NAME_SIZE: f32 = 19.0;

#[derive(Component)]
struct McpWindow;

#[derive(Component, Default)]
struct ServerList {
    catalog: Option<Result<Arc<McpCatalog>, String>>,
    cards: HashMap<Uuid, Entity>,
    notice: Option<Entity>,
}

#[derive(Component)]
struct ServerCard(McpServer);

#[derive(Component)]
struct ConnectionLabel;

pub(super) fn install(app: &mut App) {
    app.add_observer(open_window)
        .add_systems(Update, refresh.after(AgentHostSystems))
        .add_systems(
            Last,
            on_native_close
                .after(CursorSystems::Update)
                .before(FinishWindowClosing),
        );
    #[cfg(feature = "brp")]
    brp::install(app);
}

fn window_root(world: &mut World) -> Option<Entity> {
    world
        .query_filtered::<Entity, With<McpWindow>>()
        .iter(world)
        .next()
}

fn open_window(_: On<OpenMcp>, mut commands: Commands) {
    commands.queue(|world: &mut World| {
        open(world);
    });
}

fn open(world: &mut World) -> bool {
    if world.resource::<AgentHost>().is_closing() {
        return false;
    }
    if let Some(root) = window_root(world) {
        if world.get::<WindowClosePhase>(root).is_none()
            && let Some(target) = widgetry_window_target(world, root)
        {
            WINIT_WINDOWS.with_borrow(|windows| {
                if let Some(window) = windows.get_window(target) {
                    window.focus_window();
                }
            });
        }
        return false;
    }
    spawn_scene(world, window())
        .unwrap_or_else(|error| panic!("Cannot open the MCP window: {error}"));
    refresh(world);
    tracing::info!("已打开 MCP 窗口");
    true
}

fn window() -> impl Scene {
    bsn! {
        Name("McpWindow")
        template(|_| Ok(McpWindow))
        @owned_widgetry_window(
            fixed_window(Window {
                title: "MCP".into(),
                resolution: WINDOW_SIZE.into(),
                position: WindowPosition::Centered(MonitorSelection::Current),
                ..default()
            }),
            FIXED_WINDOW_CONTROLS,
            WidgetryWindowBackground::Theme,
            Default::default(),
            bsn_list! {
                WidgetryWindowTitle WidgetryText
                Node { margin: UiRect::left(px(PADDING)) }
                Pickable::IGNORE
            },
            bsn_list! {
                Node { width: percent(100), height: percent(100), padding: UiRect::all(px(PADDING)),
                    flex_direction: FlexDirection::Column }
                Children [
                    Name("McpScroll")
                    @WidgetryScrollArea { @children: bsn_list! {
                        Name("McpServerList")
                        template(|_| Ok(ServerList::default()))
                        Node { width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column,
                            row_gap: px(CARD_GAP), flex_shrink: 0.0 }
                    } }
                    Node { flex_grow: 1.0, min_height: px(0) }
                ]
            }
        )
    }
}

fn refresh(world: &mut World) {
    let Some(list) = world
        .query_filtered::<Entity, With<ServerList>>()
        .iter(world)
        .next()
    else {
        return;
    };
    let current = world.resource::<AgentHost>().mcp_catalog();
    let shown = world
        .get::<ServerList>(list)
        .unwrap_or_else(|| panic!("Missing MCP server list"));
    if shown
        .catalog
        .as_ref()
        .is_some_and(|shown| match (shown, &current) {
            (Ok(shown), Ok(current)) => Arc::ptr_eq(shown, current),
            (Err(shown), Err(current)) => shown == current,
            _ => false,
        })
    {
        return;
    }
    let mut cards = shown.cards.clone();
    if let Some(notice) = shown.notice {
        world.despawn(notice);
    }
    let servers = current
        .as_ref()
        .map_or(&[][..], |catalog| catalog.servers.as_slice());
    cards.retain(|id, entity| {
        let retained = servers.iter().any(|server| server.id == *id);
        if !retained {
            world.despawn(*entity);
        }
        retained
    });
    for server in servers {
        if let Some(&entity) = cards.get(&server.id) {
            update_card(world, entity, server);
        } else {
            let entity = spawn_scene(world, card(server.clone()))
                .unwrap_or_else(|error| panic!("Cannot create MCP card: {error}"));
            world.entity_mut(entity).insert(ChildOf(list));
            cards.insert(server.id, entity);
        }
    }
    let notice = match &current {
        Ok(catalog) if catalog.servers.is_empty() => {
            Some(("McpEmpty", "暂无 MCP 服务器".to_owned()))
        }
        Err(error) => Some(("McpError", error.clone())),
        _ => None,
    }
    .map(|(name, text)| {
        let scene = bsn! { Name(name) @line(text) };
        let entity = spawn_scene(world, scene)
            .unwrap_or_else(|error| panic!("Cannot create MCP status: {error}"));
        world.entity_mut(entity).insert(ChildOf(list));
        entity
    });
    world.entity_mut(list).insert(ServerList {
        catalog: Some(current),
        cards,
        notice,
    });
}

fn card(server: McpServer) -> impl Scene {
    let name = server.name.clone();
    let status = connection_label(&server);
    let toggle = details::toggle(
        server.id,
        matches!(server.connection, McpConnection::Connected { .. }),
    );
    #[cfg(feature = "brp")]
    let address = brp::card_address(server.id);
    let card = bsn! {
        template(move |_| Ok(ServerCard(server.clone())))
        Node { width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column,
            row_gap: px(TITLE_GAP), flex_shrink: 0.0,
            padding: UiRect::all(px(CARD_PADDING)), border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(6)) }
        template(|_| Ok(BorderColor::all(DIVIDER)))
        Children [
            @line(name) TextFont { font_size: NAME_SIZE, weight: FontWeight::SEMIBOLD }--
            @line(status) template(|_| Ok(ConnectionLabel))--
            @{toggle}
        ]
    };
    #[cfg(feature = "brp")]
    let card = bsn! { @{card} template(move |_| Ok(address.clone())) };
    card
}

fn update_card(world: &mut World, entity: Entity, server: &McpServer) {
    let previous = world
        .get::<ServerCard>(entity)
        .unwrap_or_else(|| panic!("Missing MCP card"));
    if previous.0 == *server {
        return;
    }
    let old_server = previous.0.clone();
    let status = connection_label(server);
    let label = world
        .get::<Children>(entity)
        .into_iter()
        .flatten()
        .copied()
        .find(|child| world.get::<ConnectionLabel>(*child).is_some())
        .unwrap_or_else(|| panic!("MCP card lost its connection label"));
    world.entity_mut(label).insert(Text(status));
    details::refresh(world, entity, &old_server, server);
    world.entity_mut(entity).insert(ServerCard(server.clone()));
}

fn connection_label(server: &McpServer) -> String {
    match &server.connection {
        McpConnection::Disabled => "已停用".to_owned(),
        McpConnection::Connecting => "已启用 · 连接中".to_owned(),
        McpConnection::Failed { reason } => format!("已启用 · 连接失败：{reason}"),
        McpConnection::Connected { tools, .. } => {
            let count = match tools {
                McpDirectory::Ready { entries } => entries.len(),
                _ => 0,
            };
            format!("已启用 · 已连接 · {count} 个工具")
        }
    }
}

fn line(text: String) -> impl Scene {
    bsn! {
        Text({text.clone()}) WidgetryText
        TextLayout { linebreak: LineBreak::WordOrCharacter }
        Node { width: percent(100), min_width: px(0) }
    }
}

fn on_native_close(
    mut requests: MessageReader<WindowCloseRequested>,
    roots: Query<Entity, With<McpWindow>>,
    mut commands: Commands,
) {
    let Ok(root) = roots.single() else {
        requests.clear();
        return;
    };
    for request in requests.read() {
        let target = request.window;
        commands.queue(move |world: &mut World| {
            if widgetry_window_target(world, root) == Some(target) {
                close(world, root);
            }
        });
    }
}

fn close(world: &mut World, root: Entity) -> bool {
    if world.get::<WindowClosePhase>(root).is_some() {
        return false;
    }
    world.entity_mut(root).insert(WindowClosePhase::Requested);
    tracing::info!("已请求关闭 MCP 窗口");
    true
}
