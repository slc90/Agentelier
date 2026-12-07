use super::{ServerCard, line};
use agentelier_bridge_connection::{McpConnection, McpDirectory, McpEntry, McpServer};
use agentelier_ui_theme::secondary_button_color_overrides;
use bevy::{prelude::*, ui_widgets::Activate};
use bevy_widgetry::{
    button::WidgetryButton,
    scene::spawn_scene,
    tabs::{WidgetryTab, WidgetryTabs},
    text::WidgetryText,
};
use uuid::Uuid;

const BODY_PADDING: f32 = 10.0;
const ROW_GAP: f32 = 8.0;

#[derive(Component, Default)]
struct Details {
    expanded: bool,
    tabs: Option<Entity>,
}

#[derive(Component)]
struct Toggle;

#[derive(Component)]
struct ToggleLabel(Uuid);

#[derive(Component)]
struct Directory {
    server: Uuid,
    category: Category,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Category {
    Tools,
    Resources,
    Prompts,
}

impl Category {
    const ALL: [Self; 3] = [Self::Tools, Self::Resources, Self::Prompts];

    fn label(self) -> &'static str {
        match self {
            Self::Tools => "工具",
            Self::Resources => "资源",
            Self::Prompts => "提示词模板",
        }
    }

    #[cfg(feature = "brp")]
    fn key(self) -> &'static str {
        match self {
            Self::Tools => "tools",
            Self::Resources => "resources",
            Self::Prompts => "prompts",
        }
    }

    fn entries(self, connection: &McpConnection) -> Option<&McpDirectory> {
        let McpConnection::Connected {
            tools,
            resources,
            prompts,
        } = connection
        else {
            return None;
        };
        Some(match self {
            Self::Tools => tools,
            Self::Resources => resources,
            Self::Prompts => prompts,
        })
    }
}

pub(super) fn toggle(id: Uuid, connected: bool) -> impl Scene {
    let button = bsn! {
        @WidgetryButton {
            @colors: secondary_button_color_overrides(),
            @children: {Some(Box::new(bsn_list! { Text("展开能力") WidgetryText
                template(move |_| Ok(ToggleLabel(id))) Pickable::IGNORE }) as Box<dyn SceneList>)},
        }
        template(|_| Ok(Toggle))
        Node { align_self: AlignSelf::FlexStart, margin: UiRect::top(px(4)), display: {
            if connected { Display::Flex } else { Display::None }
        } }
        on(|event: On<Activate>, parents: Query<&ChildOf, With<Toggle>>, mut commands: Commands| {
            let card = parents.get(event.entity).unwrap_or_else(|error| panic!("Missing MCP card for toggle: {error}")).parent();
            commands.queue(move |world: &mut World| { toggle_details(world, card); });
        })
    };
    #[cfg(feature = "brp")]
    let button = {
        let address = address(id, "expand");
        bsn! { @{button} template(move |_| Ok(address.clone())) }
    };
    button
}

fn toggle_details(world: &mut World, card: Entity) {
    let Some(server) = world.get::<ServerCard>(card).map(|card| card.0.clone()) else {
        return;
    };
    if !matches!(&server.connection, McpConnection::Connected { .. }) {
        return;
    }
    let (expanded, tabs) = world
        .get::<Details>(card)
        .map_or((true, None), |details| (!details.expanded, details.tabs));
    let tabs = match tabs {
        Some(tabs) => tabs,
        None => {
            let tabs = spawn_scene(world, tabs_scene(&server))
                .unwrap_or_else(|error| panic!("Cannot build MCP capability tabs: {error}"));
            world.entity_mut(tabs).insert(ChildOf(card));
            tabs
        }
    };
    world.entity_mut(card).insert(Details {
        expanded,
        tabs: Some(tabs),
    });
    sync_visibility(world, card, true, expanded, Some(tabs));
}

pub(super) fn refresh(world: &mut World, card: Entity, before: &McpServer, after: &McpServer) {
    let (expanded, tabs) = world
        .get::<Details>(card)
        .map_or((false, None), |details| (details.expanded, details.tabs));
    let connected = matches!(&after.connection, McpConnection::Connected { .. });
    sync_visibility(world, card, connected, expanded, tabs);
    if tabs.is_some() {
        for category in Category::ALL {
            let new = category.entries(&after.connection);
            if category.entries(&before.connection) == new {
                continue;
            }
            let directory = world
                .query::<(Entity, &Directory)>()
                .iter(world)
                .find(|(_, directory)| {
                    directory.server == after.id && directory.category == category
                })
                .map(|(entity, _)| entity)
                .unwrap_or_else(|| panic!("MCP card lost a capability directory"));
            world.entity_mut(directory).despawn_children();
            for row in directory_rows(category, new) {
                let row = spawn_scene(world, row).unwrap_or_else(|error| {
                    panic!("Cannot update MCP capability directory: {error}")
                });
                world.entity_mut(row).insert(ChildOf(directory));
            }
        }
    }
}

fn sync_visibility(
    world: &mut World,
    card: Entity,
    connected: bool,
    expanded: bool,
    tabs: Option<Entity>,
) {
    let button = world
        .get::<Children>(card)
        .into_iter()
        .flatten()
        .copied()
        .find(|child| world.get::<Toggle>(*child).is_some())
        .unwrap_or_else(|| panic!("MCP card lost its expand button"));
    set_display(world, button, connected);
    if let Some(tabs) = tabs {
        set_display(world, tabs, connected && expanded);
    }
    let id = world
        .get::<ServerCard>(card)
        .unwrap_or_else(|| panic!("Missing MCP server card"))
        .0
        .id;
    let label = world
        .query::<(Entity, &ToggleLabel)>()
        .iter(world)
        .find(|(_, label)| label.0 == id)
        .map(|(entity, _)| entity)
        .unwrap_or_else(|| panic!("MCP card lost its button label"));
    let mut text = world
        .get_mut::<Text>(label)
        .unwrap_or_else(|| panic!("MCP button label has no text"));
    let next = if expanded {
        "收起能力"
    } else {
        "展开能力"
    };
    if text.0 != next {
        text.0 = next.to_owned();
    }
}

fn set_display(world: &mut World, entity: Entity, visible: bool) {
    let mut node = world
        .get_mut::<Node>(entity)
        .unwrap_or_else(|| panic!("MCP details have no layout node"));
    let display = if visible {
        Display::Flex
    } else {
        Display::None
    };
    if node.display != display {
        node.display = display;
    }
}

fn tabs_scene(server: &McpServer) -> impl Scene + use<> {
    let children: Vec<Box<dyn Scene>> = Category::ALL
        .into_iter()
        .map(|category| {
            let caption = category.label();
            let header = bsn! { Text(caption) WidgetryText };
            #[cfg(feature = "brp")]
            let header = {
                let address = address(server.id, format!("tab/{}", category.key()));
                bsn! { @{header} template(move |_| Ok(address.clone())) }
            };
            let header = Box::new(header) as Box<dyn Scene>;
            let content = Box::new(directory_scene(
                server.id,
                category,
                category.entries(&server.connection),
            )) as Box<dyn Scene>;
            Box::new(bsn! { @WidgetryTab { @header: {Some(header)}, @content: {Some(content)} } })
                as Box<dyn Scene>
        })
        .collect();
    let children = Box::new(children) as Box<dyn SceneList>;
    bsn! {
        @WidgetryTabs { @children: { Some(children) } }
        Node { width: percent(100), flex_shrink: 0.0 }
    }
}

fn directory_scene(
    id: Uuid,
    category: Category,
    discovery: Option<&McpDirectory>,
) -> impl Scene + use<> {
    let rows = directory_rows(category, discovery);
    let scene = bsn! {
        template(move |_| Ok(Directory { server: id, category }))
        Node {
            width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column,
            padding: UiRect::all(px(BODY_PADDING)), row_gap: px(ROW_GAP),
        }
        Children [{rows}]
    };
    #[cfg(feature = "brp")]
    let scene = {
        let address = address(id, format!("directory/{}", category.key()));
        bsn! { @{scene} template(move |_| Ok(address.clone())) }
    };
    scene
}

fn directory_rows(category: Category, discovery: Option<&McpDirectory>) -> Vec<Box<dyn Scene>> {
    match discovery {
        Some(McpDirectory::Ready { entries }) => entries
            .iter()
            .map(|entry| Box::new(row(entry)) as Box<dyn Scene>)
            .collect(),
        Some(McpDirectory::Loading) => {
            vec![Box::new(line(format!("正在发现{}", category.label())))]
        }
        Some(McpDirectory::Failed { reason }) => vec![Box::new(line(reason.clone()))],
        Some(McpDirectory::Empty) | None => {
            vec![Box::new(line(format!("暂无{}", category.label())))]
        }
    }
}

fn row(entry: &McpEntry) -> impl Scene + use<> {
    let mut lines: Vec<Box<dyn Scene>> = vec![Box::new(line(entry.name.clone()))];
    if let Some(description) = &entry.description {
        lines.push(Box::new(line(description.clone())));
    }
    bsn! {
        Node { width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column }
        Children [{lines}]
    }
}

#[cfg(feature = "brp")]
fn address(id: Uuid, suffix: impl std::fmt::Display) -> agentelier_ui_runtime::brp::BrpEntity {
    agentelier_ui_runtime::brp::BrpEntity::new("mcp", format!("server/{id}/{suffix}"))
}

#[cfg(feature = "brp")]
pub(super) fn inspect(world: &World, card: Entity) -> (bool, Option<usize>) {
    world.get::<Details>(card).map_or((false, None), |details| {
        let selected = details
            .tabs
            .and_then(|tabs| WidgetryTabs::selected_index(world, tabs).ok());
        (details.expanded, selected)
    })
}
