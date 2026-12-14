use crate::flat_button::flat_colors;
use agentelier_ui_theme as theme;
use bevy::{
    input_focus::tab_navigation::TabIndex,
    prelude::*,
    ui::{GridPlacement, Val2},
    ui_widgets::Activate,
    window::{PrimaryWindow, WindowResizeConstraints},
};
use bevy_widgetry::{button::WidgetryButton, icon::WidgetryIcon};
use bevy_widgetry_asset::BuiltinIcon;

const SIDEBAR_SHARE: f32 = 1.0;
const CONTENT_SHARE: f32 = 3.0;
const DIVIDER_WIDTH: f32 = 1.0;
const CHAT_MIN_WIDTH: f32 = 629.0;
const CHAT_MIN_HEIGHT: f32 = 916.0;
// Match the Widgetry window frame and title bar when converting from chat to client size.
const WINDOW_BORDER_WIDTH: f32 = 1.0;
const TITLE_BAR_HEIGHT: f32 = 36.0;
// Match the inside of Widgetry's 8 px window corner and 1 px frame border.
const SIDEBAR_CORNER_RADIUS: f32 = 7.0;
const TOGGLE_INSET: f32 = 2.0;
const TOGGLE_WIDTH: f32 = 16.0;
const TOGGLE_HEIGHT: f32 = 44.0;
const TOGGLE_ICON_SIZE: u32 = 12;

pub fn centered_title_item() -> impl Scene {
    // The title content slot excludes the right-hand controls. Center on the viewport instead.
    bsn! {
        Node {
            position_type: PositionType::Absolute, left: Val::Vw(50.0), top: percent(50),
            margin: UiRect::left(px(-WINDOW_BORDER_WIDTH)),
            align_items: AlignItems::Center, justify_content: JustifyContent::Center,
        }
        UiTransform { translation: Val2::percent(-50, -50) }
        Pickable::IGNORE
    }
}

#[derive(Component, FromTemplate)]
#[cfg_attr(feature = "brp", derive(Reflect), reflect(Component))]
pub(super) struct SidebarToggle {
    sidebar: Entity,
    divider: Entity,
    content: Entity,
    collapsed: bool,
}

#[derive(Component, Clone, Default)]
struct SidebarToggleChevron;

pub(super) fn window_resize_constraints() -> WindowResizeConstraints {
    WindowResizeConstraints {
        min_width: minimum_window_width(false),
        min_height: CHAT_MIN_HEIGHT + TITLE_BAR_HEIGHT + 2.0 * WINDOW_BORDER_WIDTH,
        ..default()
    }
}

fn minimum_window_width(sidebar_collapsed: bool) -> f32 {
    let workspace_width = if sidebar_collapsed {
        CHAT_MIN_WIDTH
    } else {
        CHAT_MIN_WIDTH * (SIDEBAR_SHARE + CONTENT_SHARE) / CONTENT_SHARE + DIVIDER_WIDTH
    };
    (workspace_width + 2.0 * WINDOW_BORDER_WIDTH).ceil()
}

pub(super) fn workspace(sidebar: impl SceneList, content: impl SceneList) -> impl Scene {
    let toggle_colors = flat_colors(
        Color::srgb_u8(52, 52, 52),
        Color::srgb_u8(68, 68, 68),
        Color::srgb_u8(78, 78, 78),
    );
    bsn! {
        Name("Workspace")
        Node {
            width: percent(100), height: percent(100), min_height: px(0),
            display: Display::Grid,
            grid_template_columns: {vec![GridTrack::flex(SIDEBAR_SHARE), GridTrack::px(DIVIDER_WIDTH), GridTrack::flex(CONTENT_SHARE)]},
            grid_template_rows: {vec![GridTrack::flex(1.0)]},
        }
        Children [
            #Sidebar Name("WorkspaceSidebar")
            BackgroundColor(theme::SIDEBAR)
            Node {
                min_width: px(0), min_height: px(0), overflow: Overflow::clip(),
                grid_column: GridPlacement::start(1),
                border_radius: BorderRadius::bottom_left(px(SIDEBAR_CORNER_RADIUS)),
            }
            Children [{sidebar}]--
            #Divider Name("WorkspaceDivider")
            Node { grid_column: GridPlacement::start(2) }
            BackgroundColor(theme::DIVIDER)
            template(|_| Ok(Pickable::IGNORE))--
            #Content Name("WorkspaceContent")
            Node {
                min_width: px(0), min_height: px(0), overflow: Overflow::clip(),
                grid_column: GridPlacement::start(3),
            }
            Children [{content}]--
            Name("WorkspaceSidebarToggle")
            @WidgetryButton {
                @colors: toggle_colors,
                @children: bsn_list! {
                    @WidgetryIcon {
                        @path: {BuiltinIcon::TreeExpand.path()},
                        @max_size: {Some(UVec2::splat(TOGGLE_ICON_SIZE))},
                    }
                    UiTransform { rotation: Rot2::PI }
                    SidebarToggleChevron Pickable::IGNORE
                },
            }
            SidebarToggle { sidebar: #Sidebar, divider: #Divider, content: #Content, collapsed: false }
            template(|_| Ok(AccessibleLabel::new("切换会话侧栏")))
            TabIndex(0) ZIndex(1)
            Node {
                position_type: PositionType::Absolute, left: px(TOGGLE_INSET), top: percent(50),
                width: px(TOGGLE_WIDTH), height: px(TOGGLE_HEIGHT), min_height: px(TOGGLE_HEIGHT),
                padding: UiRect::ZERO, border: UiRect::ZERO, border_radius: BorderRadius::MAX,
            }
            UiTransform { translation: Val2::px(0.0, -TOGGLE_HEIGHT / 2.0) }
            on(toggle_sidebar)
        ]
    }
}

fn toggle_sidebar(
    event: On<Activate>,
    mut toggles: Query<&mut SidebarToggle>,
    mut nodes: Query<&mut Node>,
    mut visibility: Query<&mut Visibility>,
    children: Query<&Children>,
    mut icons: Query<&mut UiTransform, With<SidebarToggleChevron>>,
    mut window: Single<&mut Window, With<PrimaryWindow>>,
) {
    let mut toggle = toggles
        .get_mut(event.entity)
        .unwrap_or_else(|error| panic!("Missing workspace sidebar toggle: {error}"));
    let [mut sidebar, mut divider, mut content] = nodes
        .get_many_mut([toggle.sidebar, toggle.divider, toggle.content])
        .unwrap_or_else(|error| panic!("Missing workspace layout nodes: {error}"));
    let mut sidebar_visibility = visibility
        .get_mut(toggle.sidebar)
        .unwrap_or_else(|error| panic!("Missing workspace sidebar visibility: {error}"));
    let icon = children
        .iter_descendants(event.entity)
        .find(|&entity| icons.contains(entity))
        .unwrap_or_else(|| panic!("Workspace sidebar toggle {} has no chevron", event.entity));
    let mut icon = icons
        .get_mut(icon)
        .unwrap_or_else(|error| panic!("Missing workspace sidebar toggle icon: {error}"));

    toggle.collapsed = !toggle.collapsed;
    let (display, placement, visibility, rotation) = if toggle.collapsed {
        (
            Display::None,
            GridPlacement::start_span(1, 3),
            Visibility::Hidden,
            Rot2::IDENTITY,
        )
    } else {
        (
            Display::Flex,
            GridPlacement::start(3),
            Visibility::Inherited,
            Rot2::PI,
        )
    };
    window.resize_constraints.min_width = minimum_window_width(toggle.collapsed);
    sidebar.display = display;
    divider.display = display;
    content.grid_column = placement;
    *sidebar_visibility = visibility;
    icon.rotation = rotation;
}
