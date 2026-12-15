#[cfg(feature = "brp")]
mod brp;
mod model;
mod rows;

use agentelier_ui_chat_session::SessionSystems;
use agentelier_ui_theme::{Wash, surface};
use bevy::{
    picking::{cursor::EntityCursor, hover::Hovered},
    prelude::*,
    ui::{OverrideClip, ScrollPosition, Val2},
    ui_widgets::Activate,
    window::{PrimaryWindow, RequestRedraw, SystemCursorIcon},
};
use bevy_widgetry::{
    button::WidgetryButtonHeadless,
    icon::{WidgetryIcon, WidgetryIconColorOverrides, WidgetryIconStateColorOverrides},
    scene::WidgetrySceneCommandsExt,
    scroll_area::{WidgetryScrollArea, WidgetryScrollAreaViewport},
    text::{WidgetryText, WidgetryTextColorOverrides, WidgetryTextStateColorOverrides},
    tooltip::WidgetryTooltipPlugin,
};
use model::Board;
use std::time::Instant;

const GOLD: Color = Color::srgb_u8(255, 223, 155);
const MINT: Color = Color::srgb_u8(175, 225, 210);
const CREAM: Color = Color::srgb_u8(255, 240, 220);
const LILAC: Color = Color::srgb_u8(229, 222, 239);
const ROSE: Color = Color::srgb_u8(255, 163, 176);
const CLOTH: Color = Color::srgba_u8(44, 38, 78, 252);
const WIDTH: f32 = 420.;
const HEADING: f32 = 54.;
const HEM: f32 = 24.;
const CRYSTAL: u32 = 36;
const HALF: f32 = CRYSTAL as f32 / 2.;
const OPEN_SECONDS: f32 = 0.35;
const CLOSE_SECONDS: f32 = 0.28;
const FLASH_SECONDS: f32 = 1.2;
const SWING: f32 = 0.16;
const REBOUND_START: f32 = 0.8;
const REBOUND: f32 = 0.018;

#[derive(Component, FromTemplate)]
struct Curtain {
    reveal: Entity,
    body: Entity,
    scroll: Entity,
    handle: Entity,
    jewel: Entity,
    badge: Entity,
    count: Entity,
    progress: f32,
}

#[derive(Component, FromTemplate)]
struct Contents;

pub(super) fn install(app: &mut App) {
    if !app.is_plugin_added::<WidgetryTooltipPlugin>() {
        app.add_plugins(WidgetryTooltipPlugin);
    }
    app.init_resource::<Board>().add_systems(
        Update,
        (model::collect, populate, animate, rows::refresh)
            .chain()
            .after(SessionSystems),
    );
    app.add_systems(
        PostUpdate,
        rows::acknowledge.after(bevy::ui::UiSystems::PostLayout),
    );
    #[cfg(feature = "brp")]
    brp::install(app);
}

fn ink(color: Color, size: f32) -> impl Scene {
    let colors = WidgetryTextColorOverrides {
        normal: WidgetryTextStateColorOverrides {
            foreground: Some(color),
        },
        ..default()
    };
    bsn! { @WidgetryText { @colors: colors } TextFont { font_size: FontSize::Px(size) } Pickable::IGNORE }
}

pub(super) fn scene() -> impl Scene {
    bsn! {
        Name("BackgroundCurtain")
        @agentelier_ui_shell::centered_title_item(crate::TITLE_ORNAMENT_OFFSET)
        GlobalZIndex(3) OverrideClip
        Curtain { reveal: #Reveal, body: #Body, scroll: #Scroll, handle: #Handle, jewel: #Jewel, badge: #Badge, count: #Count, progress: 0. }
        Node { display: Display::None, width: px(WIDTH), height: px(0) }
        Children [
            Node { position_type: PositionType::Absolute, top: px(0), width: percent(100),
                align_items: AlignItems::Center, flex_direction: FlexDirection::Column } Pickable::IGNORE
            Children [
                #Reveal Node { display: Display::None, width: percent(100), margin: UiRect::top(px(HALF)),
                    overflow: Overflow::clip(), flex_shrink: 0. } Pickable::IGNORE
                Children [
                    #Body Name("BackgroundPanel")
                    Node { width: percent(100), max_height: Val::Vh(60.), flex_direction: FlexDirection::Column,
                        padding: UiRect::horizontal(px(12)), border: UiRect::new(px(1), px(1), px(0), px(1)),
                        border_radius: BorderRadius::bottom(px(35)) }
                    BackgroundColor(CLOTH) @surface(Wash::Glaze)
                    BorderColor::all(GOLD.with_alpha(0.7))
                    Children [
                        @heading()--
                        #Scroll Name("BackgroundScroll") @WidgetryScrollArea {
                            @scrollbar_thickness: 7.,
                            @children: bsn_list! {
                                Contents Node { width: percent(100), min_width: px(0), flex_shrink: 0., flex_direction: FlexDirection::Column }
                            }
                        }
                        Node { width: percent(100), flex_grow: 1., min_height: px(0), min_width: px(0) }--
                        Node { height: px(HEM), flex_shrink: 0., column_gap: px(8), align_items: AlignItems::Center,
                            padding: UiRect::horizontal(px(20)) } Pickable::IGNORE
                        Children [
                            @rows::rule(false)-- Text("✦") @ink(GOLD, 14.)-- @rows::rule(true)
                        ]
                    ]
                ]--
                #Handle Name("BackgroundPendant") @WidgetryButtonHeadless
                template(|_| Ok(EntityCursor::System(SystemCursorIcon::Pointer)))
                template(|_| Ok(AccessibleLabel::new("展开或收起后台任务")))
                Node { position_type: PositionType::Absolute, top: px(0), width: px(CRYSTAL as f32), height: px(CRYSTAL as f32),
                    margin: UiRect::top(px(-HALF)), align_items: AlignItems::Center, justify_content: JustifyContent::Center }
                on(toggle)
                Children [
                    #Jewel Pickable::IGNORE
                    Node { width: px(13), height: px(17), border_radius: BorderRadius::MAX,
                        align_items: AlignItems::Center, justify_content: JustifyContent::Center }
                    template(|_| Ok(BoxShadow::new(GOLD, px(0), px(0), px(2), px(12))))
                    Children [
                        @WidgetryIcon {
                            @path: agentelier_ui_assets::task_crystal(),
                            @max_size: {Some(UVec2::splat(CRYSTAL))},
                            @colors: {WidgetryIconColorOverrides {
                                normal: WidgetryIconStateColorOverrides {foreground: Some(Color::WHITE)}, ..default()
                            }},
                        }
                        Node { flex_shrink: 0. } Pickable::IGNORE
                    ]--
                    #Badge Pickable::IGNORE
                    Node { position_type: PositionType::Absolute, left: px(28), top: px(2),
                        min_width: px(16), height: px(16), border_radius: BorderRadius::MAX,
                        padding: UiRect::horizontal(px(3)), border: UiRect::all(px(1)),
                        align_items: AlignItems::Center, justify_content: JustifyContent::Center }
                    BackgroundColor(CLOTH) BorderColor::all(GOLD.with_alpha(0.75))
                    Children [
                        #Count Text("") @ink(GOLD, 12.) Node { flex_shrink: 0. }
                    ]
                ]
            ]
        ]
    }
}

fn heading() -> impl Scene {
    bsn! {
        Node { height: px(HEADING), flex_shrink: 0., align_items: AlignItems::Center,
            column_gap: px(12), padding: UiRect::horizontal(px(18)) }
        Pickable::IGNORE
        Children [
            @rows::rule(false)-- Text("✦") @ink(GOLD, 15.)--
            Text("后台任务") @ink(CREAM, 20.)--
            Text("✦") @ink(GOLD, 15.)-- @rows::rule(true)
        ]
    }
}

fn toggle(_: On<Activate>, mut board: ResMut<Board>) {
    board.toggle();
}

fn populate(
    board: Res<Board>,
    curtains: Query<Ref<Curtain>>,
    contents: Query<Entity, With<Contents>>,
    children: Query<&Children>,
    mut viewports: Query<&mut ScrollPosition, With<WidgetryScrollAreaViewport>>,
    mut previous: Local<Option<agentelier_bridge_connection::SessionId>>,
    mut nodes: Query<&mut Node>,
    mut texts: Query<&mut Text>,
    mut commands: Commands,
) {
    let Ok(curtain) = curtains.single() else {
        return;
    };
    if !board.is_changed() && !curtain.is_added() {
        return;
    }
    let running = board.tasks().filter(|task| task.finished.is_none()).count();
    nodes
        .get_mut(curtain.badge)
        .unwrap_or_else(|error| panic!("Missing task badge: {error}"))
        .display = if running > 0 && !board.open {
        Display::Flex
    } else {
        Display::None
    };
    texts
        .get_mut(curtain.count)
        .unwrap_or_else(|error| panic!("Missing running task count: {error}"))
        .0 = running.to_string();
    let selected = board.groups.first().filter(|g| g.selected).map(|g| g.id);
    if selected != *previous {
        *previous = selected;
        if let Ok(parts) = children.get(curtain.scroll) {
            for child in parts.iter() {
                if let Ok(mut position) = viewports.get_mut(child) {
                    position.y = 0.;
                }
            }
        }
    }
    let owner = contents
        .single()
        .unwrap_or_else(|error| panic!("Missing task list: {error}"));
    commands.entity(owner).despawn_children();
    let (height, items) = rows::list(&board);
    nodes
        .get_mut(curtain.body)
        .unwrap_or_else(|error| panic!("Missing curtain panel: {error}"))
        .height = px(HEADING + height + HEM + 1.);
    commands
        .spawn_scene_with_error_handler(items)
        .insert(ChildOf(owner));
}

fn animate(
    time: Res<Time>,
    board: Res<Board>,
    window: Single<&Window, With<PrimaryWindow>>,
    mut curtains: Query<(Entity, &mut Curtain)>,
    mut nodes: Query<&mut Node>,
    mut transforms: Query<&mut UiTransform>,
    hovered: Query<&Hovered>,
    mut lights: Query<&mut BoxShadow>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    let Ok((root, mut curtain)) = curtains.single_mut() else {
        return;
    };
    let visible = board.open || curtain.progress > 0. || !board.groups.is_empty();
    let display = if visible {
        Display::Flex
    } else {
        Display::None
    };
    nodes
        .get_mut(root)
        .unwrap_or_else(|error| panic!("Missing curtain: {error}"))
        .map_unchanged(|node| &mut node.display)
        .set_if_neq(display);
    if !visible || !window.visible {
        return;
    }
    let step = if board.open {
        time.delta_secs() / OPEN_SECONDS
    } else {
        -time.delta_secs() / CLOSE_SECONDS
    };
    let t = (curtain.progress + step).clamp(0., 1.);
    if t != curtain.progress {
        curtain.progress = t;
        let rise = (t / REBOUND_START).min(1.);
        let settle = ((t - REBOUND_START) / (1. - REBOUND_START)).max(0.);
        let eased = rise * rise * (3. - 2. * rise)
            - REBOUND * (settle * std::f32::consts::PI).sin().powi(2);
        nodes
            .get_mut(curtain.reveal)
            .unwrap_or_else(|error| panic!("Missing curtain clip: {error}"))
            .display = if t > 0. { Display::Flex } else { Display::None };
        transforms
            .get_mut(curtain.body)
            .unwrap_or_else(|error| panic!("Missing curtain body: {error}"))
            .translation = Val2::percent(0., 100. * (eased - 1.));
        let mut handle = nodes
            .get_mut(curtain.handle)
            .unwrap_or_else(|error| panic!("Missing pendant: {error}"));
        handle.top = percent(100. * eased);
        handle.margin.top = px(-HALF + HALF * eased);
        redraw.write(RequestRedraw);
    }
    let hover = hovered
        .get(curtain.handle)
        .unwrap_or_else(|error| panic!("Missing pendant hover: {error}"))
        .0;
    let mut jewel = transforms
        .get_mut(curtain.jewel)
        .unwrap_or_else(|error| panic!("Missing crystal: {error}"));
    jewel.rotation = Rot2::radians(SWING * (t * std::f32::consts::TAU * 1.5).sin());
    jewel.scale = Vec2::splat(if hover { 1.09 } else { 1. });
    let light = if board.tasks().any(model::Task::failed) {
        ROSE
    } else if board.tasks().all(|t| t.finished.is_some()) {
        MINT
    } else {
        GOLD
    };
    let now = Instant::now();
    let flash = board
        .tasks()
        .filter_map(|task| task.finished.map(|(_, at)| at))
        .max()
        .map(|at| now.saturating_duration_since(at).as_secs_f32() / FLASH_SECONDS)
        .filter(|age| *age < 1.);
    let alpha = if hover {
        0.95
    } else if let Some(age) = flash {
        0.6 + 0.38 * (age * std::f32::consts::TAU * 2.).cos()
    } else {
        0.48 + 0.27 * (time.elapsed_secs() * 2.7).sin()
    };
    lights
        .get_mut(curtain.jewel)
        .unwrap_or_else(|error| panic!("Missing pendant glow: {error}"))
        .0[0]
        .color = light.with_alpha(alpha);
}
