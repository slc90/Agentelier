mod model;

use agentelier_bridge_connection::{SessionId, TurnId};
use agentelier_ui_bookmark::{Bookmark, BookmarkPlugin};
use agentelier_ui_chat_session::address_scene;
use bevy::{
    prelude::*,
    text::{FontSource, LineBreak},
};
use bevy_widgetry::{
    scene::WidgetrySceneCommandsExt,
    scroll_area::{ScrollAxis, WidgetryScrollArea},
    text::{WidgetryText, WidgetryTextColorOverrides, WidgetryTextStateColorOverrides},
};
use model::State;
pub use model::tool_action;
pub(super) use model::{Call, Log};

const GLASS: Color = Color::srgba_u8(44, 38, 78, 214);
const EDGE: Color = Color::srgba_u8(228, 205, 253, 95);
const GOLD: Color = Color::srgb_u8(255, 223, 155);
const MINT: Color = Color::srgb_u8(175, 225, 210);
const CREAM: Color = Color::srgb_u8(255, 240, 220);
const LILAC: Color = Color::srgb_u8(229, 222, 239);
const ROSE: Color = Color::srgb_u8(255, 163, 176);
const LINE_HEIGHT: f32 = 30.;
const MAX_LINES: usize = 6;
const TRACK: f32 = 10.;
const INSET: f32 = 8.;
const DIVIDER: f32 = 1.;
const COLLAPSED_WIDTH: f32 = 264.;
const EXPANDED_WIDTH: f32 = 590.;

#[derive(Component, FromTemplate)]
struct Panel {
    bubble: Entity,
    summary: Entity,
    bookmark: Entity,
    details: Entity,
}

#[derive(Component)]
struct Rows(Entity);

pub(super) fn install(app: &mut App) {
    app.add_plugins(BookmarkPlugin).add_systems(
        Update,
        refresh
            .after(crate::transcript::render)
            .before(crate::transcript::show_progress),
    );
    #[cfg(feature = "brp")]
    agentelier_ui_runtime::brp::register_method(
        app,
        "chat_work_logs",
        "Read mounted turn bookmarks, summaries, step counts and open state without command arguments or outputs.",
        report,
    );
}

pub(super) fn scene(session: SessionId, turn: TurnId) -> impl Scene {
    let address = format!("session/{session}/tools/{turn}/bookmark");
    bsn! {
        Name("ChatWorkLog")
        Panel { bubble: #Bubble, summary: #Summary, bookmark: #Bookmark, details: #Details }
        Node { width: percent(100), align_items: AlignItems::Start, flex_shrink: 0. }
        Children [
            #Bubble Name("ChatWorkBubble")
            Node { min_width: px(0), max_width: percent(100), flex_direction: FlexDirection::Column,
                border: UiRect::all(px(1)), border_radius: BorderRadius::all(px(23)),
                padding: UiRect::horizontal(px(13)) }
            BackgroundColor(GLASS) BorderColor::all(EDGE)
            Children [
                Node { min_height: px(45), column_gap: px(10), align_items: AlignItems::Center }
                Children [
                    @marker("✦", GOLD, 22.)--
                    #Summary Text("") @ink(CREAM, 18.)
                    Node { min_width: px(0), flex_grow: 1. }
                    TextLayout { linebreak: LineBreak::WordOrCharacter }--
                    #Bookmark @Bookmark @address_scene(address)
                    template(|_| Ok(AccessibleLabel::new("展开或收起本轮工作记录")))
                    Node { align_self: AlignSelf::Start, margin: UiRect::top(px(-3)) }
                ]--
                #Details Node { display: Display::None, width: percent(100), padding: UiRect::vertical(px(INSET)),
                    border: UiRect::top(px(DIVIDER)), max_height: Val::Vh(30.) } BorderColor::all(EDGE)
            ]
        ]
    }
}

fn marker(mark: &'static str, color: Color, size: f32) -> impl Scene {
    bsn! {
        Node { width: px(22), flex_shrink: 0., justify_content: JustifyContent::Center } Pickable::IGNORE
        Children [ Text(mark) @ink(color, size) ]
    }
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

fn steps(log: &Log) -> impl Scene + use<> {
    let mut rows: Vec<Box<dyn Scene>> = Vec::with_capacity(log.steps.len());
    for step in &log.steps {
        let (mark, color) = match step.state {
            State::Running | State::Background => ("✦", GOLD),
            State::Complete => ("✓", MINT),
            State::Failed => ("×", ROSE),
            State::Stopped => ("–", LILAC),
            State::Unconfirmed => ("!", ROSE),
            State::Pending => ("·", LILAC),
        };
        let text = step.text.clone();
        let foreground = if matches!(step.state, State::Running | State::Background) {
            GOLD
        } else {
            LILAC
        };
        rows.push(Box::new(bsn! {
            Node { height: px(LINE_HEIGHT), flex_shrink: 0., align_items: AlignItems::Center, column_gap: px(7) }
            Children [
                @marker(mark, color, 18.)--
                Text(text) TextColor(foreground) Pickable::IGNORE
                template(|_| Ok(TextFont { font: FontSource::list([FontSource::family("Consolas"), FontSource::family("Microsoft YaHei")]), font_size: FontSize::Px(16.), ..default() }))
                TextLayout::linebreak(LineBreak::NoWrap) Node { flex_shrink: 0. }
            ]
        }));
    }
    bsn! {
        Node { flex_direction: FlexDirection::Column, flex_shrink: 0., align_items: AlignItems::Start }
        Children [{rows}]
    }
}

fn history(log: &Log, session: SessionId, turn: TurnId, owner: Entity) -> impl Scene + use<> {
    let content = steps(log);
    let address = format!("session/{session}/tools/{turn}/history");
    bsn! {
        Name("ChatWorkHistory") @address_scene(address)
        @WidgetryScrollArea {
            @axis: ScrollAxis::Both,
            @scrollbar_thickness: TRACK,
            @children: bsn_list! {
                template(move |_| Ok(Rows(owner)))
                Node { flex_shrink: 0. }
                Children [ @content ]
            }
        }
        Node { width: percent(100), height: percent(100), min_width: px(0) }
    }
}

fn refresh(
    panels: Query<(&crate::projection::EntryKey, &Panel, Ref<Log>)>,
    mut bookmarks: Query<&mut Bookmark>,
    mut reading: ResMut<crate::reading::Reading>,
    rows: Query<(Entity, &Rows)>,
    mut nodes: Query<&mut Node>,
    mut texts: Query<&mut Text>,
    mut commands: Commands,
) {
    for (key, panel, log) in &panels {
        let crate::projection::EntryKey::Tool(session, turn) = *key else {
            unreachable!("Missing tool row key")
        };
        let mut bookmark = bookmarks
            .get_mut(panel.bookmark)
            .unwrap_or_else(|error| panic!("Missing work bookmark: {error}"));
        if reading.expand == Some(turn) {
            bookmark.expand();
            reading.expand = None;
        }
        if !bookmark.is_changed() && !log.is_changed() {
            continue;
        }
        let expanded = bookmark.expanded();
        let mut bubble = nodes
            .get_mut(panel.bubble)
            .unwrap_or_else(|error| panic!("Missing work bubble: {error}"));
        bubble.width = if expanded {
            px(EXPANDED_WIDTH)
        } else {
            px(COLLAPSED_WIDTH)
        };
        texts
            .get_mut(panel.summary)
            .unwrap_or_else(|error| panic!("Missing work summary: {error}"))
            .0
            .clone_from(&log.summary);
        let mut details = nodes
            .get_mut(panel.details)
            .unwrap_or_else(|error| panic!("Missing details slot: {error}"));
        if !expanded {
            details.display = Display::None;
            commands.entity(panel.details).despawn_children();
            continue;
        }
        details.display = Display::Flex;
        let height = LINE_HEIGHT * log.steps.len().min(MAX_LINES) as f32 + TRACK;
        details.height = px(height + INSET * 2. + DIVIDER);
        // Keep the scroll viewport alive when a step finishes or another one starts.
        if let Some((parent, _)) = rows.iter().find(|(_, rows)| rows.0 == panel.details) {
            commands.entity(parent).despawn_children();
            commands
                .spawn_scene_with_error_handler(steps(&log))
                .insert(ChildOf(parent));
        } else {
            commands
                .spawn_scene_with_error_handler(history(&log, session, turn, panel.details))
                .insert(ChildOf(panel.details));
        }
    }
}

#[cfg(feature = "brp")]
#[derive(serde::Serialize, schemars::JsonSchema)]
struct LogView {
    session: String,
    turn: String,
    bookmark: u64,
    summary: String,
    expanded: bool,
    steps: usize,
    running: usize,
    background: usize,
    failed: usize,
    stopped: usize,
    unconfirmed: usize,
}

#[cfg(feature = "brp")]
fn report(
    In(params): agentelier_ui_runtime::brp::Request,
    panels: Query<(&crate::projection::EntryKey, &Panel, &Log)>,
    bookmarks: Query<&Bookmark>,
) -> Result<Vec<LogView>, agentelier_ui_runtime::brp::BrpError> {
    params?;
    Ok(panels
        .iter()
        .map(|(key, panel, log)| {
            let crate::projection::EntryKey::Tool(session, turn) = key else {
                unreachable!("Missing tool row key")
            };
            LogView {
                session: session.to_string(),
                turn: turn.to_string(),
                bookmark: panel.bookmark.to_bits(),
                summary: log.summary.clone(),
                expanded: bookmarks
                    .get(panel.bookmark)
                    .unwrap_or_else(|error| panic!("Missing work bookmark: {error}"))
                    .expanded(),
                steps: log.steps.len(),
                running: log
                    .steps
                    .iter()
                    .filter(|s| matches!(s.state, State::Running | State::Background))
                    .count(),
                background: log
                    .steps
                    .iter()
                    .filter(|s| s.state == State::Background)
                    .count(),
                failed: log
                    .steps
                    .iter()
                    .filter(|s| s.state == State::Failed)
                    .count(),
                stopped: log
                    .steps
                    .iter()
                    .filter(|s| s.state == State::Stopped)
                    .count(),
                unconfirmed: log
                    .steps
                    .iter()
                    .filter(|s| s.state == State::Unconfirmed)
                    .count(),
            }
        })
        .collect())
}
