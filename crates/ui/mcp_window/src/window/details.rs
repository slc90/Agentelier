use super::{ServerCard, line};
use agentelier_bridge_connection::{McpConnection, McpDirectory, McpEntry, McpServer};
use agentelier_ui_theme::{DIVIDER, WORKSPACE, secondary_button_color_overrides};
use bevy::{
    picking::pointer::PointerButton,
    prelude::*,
    text::{FontWeight, LineBreak},
};
use bevy_widgetry::{
    button::{WidgetryButton, WidgetryButtonColorOverrides},
    collapsible::{WidgetryCollapsible, WidgetryCollapsibleColorOverrides},
    scene::spawn_scene,
    tabs::{
        WidgetryTab, WidgetryTabColorOverrides, WidgetryTabInteractionColorOverrides,
        WidgetryTabStateColorOverrides, WidgetryTabs, WidgetryTabsColorOverrides,
    },
    text::WidgetryText,
};
use uuid::Uuid;

const STATUS_SIZE: f32 = 9.0;
const HEADER_GAP: f32 = 8.0;
const NAME_SIZE: f32 = 19.0;
const BODY_PADDING: f32 = 8.0;
const ROW_GAP: f32 = 8.0;
const TAB_RADIUS: f32 = 6.0;
const TAB_GAP: f32 = 6.0;

const ENABLED_DOT: Color = Color::srgb_u8(0x8B, 0xDD, 0xC8);
const DISABLED_DOT: Color = Color::srgb_u8(0xA4, 0x9A, 0xB8);
const FAILED_DOT: Color = Color::srgb_u8(0xFF, 0x9F, 0xAC);
const TAB_SELECTION: Color = agentelier_ui_theme::SELECTED;

#[derive(Component, Default)]
struct RestoreExpanded(bool);

#[derive(Component)]
struct CardHeader(Uuid);

#[derive(Component, FromTemplate)]
struct HeaderParts {
    dot: Entity,
    hint: Entity,
    error: Entity,
}

#[cfg(feature = "brp")]
#[derive(Component)]
struct TabsFor(Uuid);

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

struct StatusView {
    color: Color,
    label: &'static str,
    hint: String,
    error: String,
}

impl StatusView {
    fn new(connection: &McpConnection) -> Self {
        let (color, label, hint) = match connection {
            McpConnection::Disabled => (DISABLED_DOT, "已停用", String::new()),
            McpConnection::Connecting => (ENABLED_DOT, "连接中", "连接中".to_owned()),
            McpConnection::Failed { .. } => (FAILED_DOT, "连接失败", String::new()),
            McpConnection::Connected { tools, .. } => {
                let count = match tools {
                    McpDirectory::Ready { entries } => entries.len(),
                    _ => 0,
                };
                (ENABLED_DOT, "已连接", format!("{count} 个工具"))
            }
        };
        let error = match connection {
            McpConnection::Failed { reason } => reason.clone(),
            _ => String::new(),
        };
        Self {
            color,
            label,
            hint,
            error,
        }
    }
}

fn text_display(text: &str) -> Display {
    if text.is_empty() {
        Display::None
    } else {
        Display::Flex
    }
}

fn connected(connection: &McpConnection) -> bool {
    matches!(connection, McpConnection::Connected { .. })
}

pub(super) fn collapsible(server: &McpServer) -> impl Scene + use<> {
    let collapsed_only = !connected(&server.connection);
    let header = Box::new(header(server)) as Box<dyn Scene>;
    let tabs = tabs_scene(server);
    let colors = WidgetryCollapsibleColorOverrides {
        background: Some(Color::NONE),
        header_background: Some(Color::NONE),
        content_background: Some(Color::NONE),
        border: Some(DIVIDER),
        separator: Some(DIVIDER),
    };
    bsn! {
        @WidgetryCollapsible {
            @expanded: false,
            @header_disabled: collapsed_only,
            @colors: colors,
            @header: {Some(header)},
            @children: bsn_list! { @{tabs} },
        }
        template(|_| Ok(RestoreExpanded::default()))
        Node { width: percent(100) }
    }
}

pub(super) fn style_chevron(world: &mut World, card: Entity) {
    let button = world
        .query::<&Children>()
        .query(world)
        .iter_descendants(card)
        .find(|&entity| world.get::<WidgetryButton>(entity).is_some())
        .unwrap_or_else(|| panic!("MCP card lost its collapsible chevron"));
    let mut colors = secondary_button_color_overrides();
    colors.normal.background = Some(Color::NONE);
    colors.normal.border = Some(Color::NONE);
    colors.disabled.background = Some(Color::NONE);
    colors.disabled.border = Some(Color::NONE);
    colors.hovered.border = Some(Color::NONE);
    colors.pressed.border = Some(Color::NONE);
    WidgetryButtonColorOverrides::set_in_world(world, button, colors)
        .unwrap_or_else(|error| panic!("Cannot style MCP card chevron: {error}"));
}

fn header(server: &McpServer) -> impl Scene + use<> {
    let id = server.id;
    let name = server.name.clone();
    let StatusView {
        color,
        label,
        hint,
        error,
    } = StatusView::new(&server.connection);
    let hint_display = text_display(&hint);
    let error_display = text_display(&error);
    #[cfg(feature = "brp")]
    let dot_address = address(id, "status");
    let dot = bsn! {
        BackgroundColor(color)
        template(move |_| Ok(AccessibleLabel::new(label)))
        Node { width: px(STATUS_SIZE), height: px(STATUS_SIZE), flex_shrink: 0.0,
            border_radius: BorderRadius::all(percent(50)) }
        Pickable::IGNORE
    };
    #[cfg(feature = "brp")]
    let dot = bsn! { @{dot} template(move |_| Ok(dot_address.clone())) };
    let header = bsn! {
        template(move |_| Ok(CardHeader(id)))
        HeaderParts { dot: #Status, hint: #Hint, error: #Error }
        Node { width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column }
        on(toggle_header)
        Children [
            Node { width: percent(100), min_width: px(0), align_items: AlignItems::Center,
                column_gap: px(HEADER_GAP) }
            Pickable::IGNORE
            Children [
                Text({name.clone()}) WidgetryText
                TextFont { font_size: NAME_SIZE, weight: FontWeight::SEMIBOLD }
                TextLayout { linebreak: LineBreak::NoWrap }
                Node { min_width: px(0), overflow: Overflow::clip() } Pickable::IGNORE
                --
                #Status @{dot}
                --
                #Hint Text({hint.clone()}) WidgetryText
                TextLayout { linebreak: LineBreak::NoWrap }
                Node { display: hint_display, flex_shrink: 0.0, margin: UiRect::left(Val::Auto) }
                Pickable::IGNORE
            ]
            --
            #Error @line(error) Node { display: error_display } Pickable::IGNORE
        ]
    };
    #[cfg(feature = "brp")]
    let header = {
        let address = address(id, "expand");
        bsn! { @{header} template(move |_| Ok(address.clone())) }
    };
    header
}

fn toggle_header(
    event: On<PointerClick>,
    headers: Query<&CardHeader>,
    cards: Query<(Entity, &ServerCard)>,
    mut commands: Commands,
) {
    if event.button != PointerButton::Primary {
        return;
    }
    let id = headers
        .get(event.entity)
        .unwrap_or_else(|error| panic!("Missing MCP header: {error}"))
        .0;
    if let Some((card, _)) = cards
        .iter()
        .find(|(_, card)| card.0.id == id && connected(&card.0.connection))
    {
        commands.queue(move |world: &mut World| {
            let Some(server) = world.get::<ServerCard>(card) else {
                return;
            };
            if connected(&server.0.connection) {
                let open = expanded(world, card);
                set_expanded(world, card, !open);
            }
        });
    }
}

fn expanded(world: &World, card: Entity) -> bool {
    WidgetryCollapsible::expanded(world, card)
        .unwrap_or_else(|error| panic!("Cannot read MCP card expansion: {error}"))
}

fn set_expanded(world: &mut World, card: Entity, expanded: bool) {
    WidgetryCollapsible::set_expanded_in_world(world, card, expanded)
        .unwrap_or_else(|error| panic!("Cannot change MCP card expansion: {error}"));
}

pub(super) fn refresh(world: &mut World, card: Entity, before: &McpServer, after: &McpServer) {
    let parts = world
        .query::<(&CardHeader, &HeaderParts)>()
        .iter(world)
        .find(|(header, _)| header.0 == after.id)
        .map(|(_, parts)| (parts.dot, parts.hint, parts.error))
        .unwrap_or_else(|| panic!("MCP card lost its header"));
    let status = StatusView::new(&after.connection);
    world.entity_mut(parts.0).insert((
        BackgroundColor(status.color),
        AccessibleLabel::new(status.label),
    ));
    for (entity, text) in [(parts.1, status.hint), (parts.2, status.error)] {
        let display = text_display(&text);
        world.entity_mut(entity).insert(Text(text));
        world
            .get_mut::<Node>(entity)
            .unwrap_or_else(|| panic!("MCP card lost its status text layout"))
            .display = display;
    }

    for category in Category::ALL {
        let new = category.entries(&after.connection);
        if category.entries(&before.connection) == new {
            continue;
        }
        let directory = world
            .query::<(Entity, &Directory)>()
            .iter(world)
            .find(|(_, directory)| directory.server == after.id && directory.category == category)
            .map(|(entity, _)| entity)
            .unwrap_or_else(|| panic!("MCP card lost a capability directory"));
        world.entity_mut(directory).despawn_children();
        for row in directory_rows(category, new) {
            let row = spawn_scene(world, row)
                .unwrap_or_else(|error| panic!("Cannot update MCP capability directory: {error}"));
            world.entity_mut(row).insert(ChildOf(directory));
        }
    }

    let is_connected = connected(&after.connection);
    if connected(&before.connection) != is_connected {
        WidgetryCollapsible::set_header_disabled_in_world(world, card, !is_connected)
            .unwrap_or_else(|error| panic!("Cannot update MCP header availability: {error}"));
        if is_connected {
            let restore = world
                .get::<RestoreExpanded>(card)
                .unwrap_or_else(|| panic!("MCP card lost its expansion preference"))
                .0;
            set_expanded(world, card, restore);
        } else {
            let restore = expanded(world, card);
            world.entity_mut(card).insert(RestoreExpanded(restore));
            set_expanded(world, card, false);
        }
    }
}

fn tabs_scene(server: &McpServer) -> impl Scene + use<> {
    #[cfg(feature = "brp")]
    let server_id = server.id;
    let children: Vec<Box<dyn Scene>> = Category::ALL
        .into_iter()
        .map(|category| {
            let caption = category.label();
            let header = bsn! {
                Text(caption) WidgetryText
                Node { border_radius: BorderRadius::all(px(TAB_RADIUS)),
                    margin: UiRect::right(px(TAB_GAP)) }
            };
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
    let colors = tabs_colors();
    let tabs = bsn! {
        @WidgetryTabs { @children: { Some(children) }, @colors: colors }
        Node { width: percent(100), flex_shrink: 0.0 }
    };
    #[cfg(feature = "brp")]
    let tabs = bsn! { @{tabs} template(move |_| Ok(TabsFor(server_id))) };
    tabs
}

fn tabs_colors() -> WidgetryTabsColorOverrides {
    let plain = |background| WidgetryTabStateColorOverrides {
        background: Some(background),
        border: Some(DIVIDER),
        ..default()
    };
    let selected = WidgetryTabStateColorOverrides {
        background: Some(TAB_SELECTION),
        border: Some(TAB_SELECTION),
        foreground: Some(agentelier_ui_theme::TEXT),
    };
    WidgetryTabsColorOverrides {
        bar_background: Some(Color::NONE),
        panel_background: Some(Color::NONE),
        separator: Some(Color::NONE),
        header: WidgetryTabColorOverrides {
            unselected: WidgetryTabInteractionColorOverrides {
                normal: plain(Color::NONE),
                hovered: plain(WORKSPACE),
                pressed: plain(WORKSPACE),
                disabled: plain(Color::NONE),
            },
            selected: WidgetryTabInteractionColorOverrides {
                normal: selected.clone(),
                hovered: selected.clone(),
                pressed: selected.clone(),
                disabled: selected,
            },
            focus_border: Some(TAB_SELECTION),
        },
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
pub(super) fn inspect(world: &mut World, card: Entity, id: Uuid) -> (bool, Option<usize>) {
    let tabs = world
        .query::<(Entity, &TabsFor)>()
        .iter(world)
        .find(|(_, owner)| owner.0 == id)
        .map(|(entity, _)| entity);
    let selected = tabs.and_then(|tabs| WidgetryTabs::selected_index(world, tabs).ok());
    (expanded(world, card), selected)
}
