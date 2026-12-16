use super::{
    Board, CREAM, GOLD, LILAC, MINT, ROSE, ink,
    model::{Group, Task},
};
use agentelier_bridge_connection::{BackgroundOutcome as Outcome, SessionId, TaskId};
use bevy::{
    picking::{cursor::EntityCursor, hover::Hovered},
    prelude::*,
    text::LineBreak,
    ui::{CalculatedClip, ComputedUiRenderTargetInfo, UiGlobalTransform},
    ui_widgets::Activate,
    window::{PrimaryWindow, SystemCursorIcon},
};
use bevy_widgetry::{
    button::WidgetryButtonHeadless,
    text::WidgetryText,
    tooltip::{TooltipContentFactory, WidgetryTooltip},
};
use std::time::Instant;

const MARK_WIDTH: f32 = 22.;
const CHEVRON_SIZE: f32 = 8.;
const GROUP_HEIGHT: f32 = 36.;
const TASK_HEIGHT: f32 = 58.;
const DIVIDER_HEIGHT: f32 = 15.;
const PREVIEW_UNITS: usize = 41;
const TOOLTIP_UNITS: usize = 88;

#[derive(Component, Clone, Copy)]
pub(super) enum Entry {
    Session(SessionId),
    Task(TaskId),
}

#[derive(Component)]
pub(super) struct TimerLabel {
    started: Instant,
    seconds: u64,
}

#[derive(Component, FromTemplate)]
pub(super) struct Pulse;

pub(super) fn list(board: &Board) -> (f32, impl Scene + use<>) {
    let mut items: Vec<Box<dyn Scene>> = Vec::new();
    let mut height = 0.;
    let now = Instant::now();
    for group in &board.groups {
        if !items.is_empty() {
            items.push(Box::new(divider()));
            height += DIVIDER_HEIGHT;
        }
        height += GROUP_HEIGHT;
        items.push(Box::new(header(group)));
        if !group.collapsed {
            for task in &group.tasks {
                items.push(Box::new(row(task, now)));
                height += TASK_HEIGHT;
            }
        }
    }
    if board.groups.is_empty() {
        items.push(Box::new(
            bsn! { Text("暂无后台任务") @ink(LILAC, 16.) Node { align_self: AlignSelf::Center } },
        ));
        height = GROUP_HEIGHT;
    }
    (
        height,
        bsn! {
            Node { width: percent(100), flex_shrink: 0., flex_direction: FlexDirection::Column }
            Children [{items}]
        },
    )
}

fn divider() -> impl Scene {
    bsn! {
        Node { height: px(DIVIDER_HEIGHT), flex_shrink: 0., align_items: AlignItems::Center, justify_content: JustifyContent::Center, column_gap: px(8) }
        Pickable::IGNORE
        Children [
            @rule(false)--
            Text("◇") @ink(GOLD, 12.)--
            @rule(true)
        ]
    }
}

pub(super) fn rule(reverse: bool) -> impl Scene {
    let colors = [
        ColorStop::auto(GOLD.with_alpha(0.)),
        ColorStop::auto(GOLD.with_alpha(0.55)),
    ];
    bsn! {
        Node { height: px(1), flex_grow: 1. } Pickable::IGNORE
        template(move |_| Ok(BackgroundGradient::from(LinearGradient::to_right(
            if reverse { colors.iter().rev().cloned().collect() } else { colors.to_vec() }
        ))))
    }
}

fn button(entry: Entry, height: f32, label: String) -> impl Scene {
    #[cfg(feature = "brp")]
    let address = {
        let key = match entry {
            Entry::Session(id) => format!("background/session/{id}"),
            Entry::Task(id) => format!("background/task/{id}"),
        };
        bsn! { template(move |_| Ok(agentelier_ui_runtime::brp::BrpEntity::new("main", key.clone()))) }
    };
    #[cfg(not(feature = "brp"))]
    let address = bsn! {};
    bsn! {
        @WidgetryButtonHeadless @address
        template(move |_| Ok(entry))
        template(move |_| Ok(AccessibleLabel::new(label.clone())))
        template(|_| Ok(EntityCursor::System(SystemCursorIcon::Pointer)))
        Node { width: percent(100), height: px(height), min_width: px(0), flex_shrink: 0.,
            align_items: AlignItems::Center, column_gap: px(8), padding: UiRect::horizontal(px(9)), border_radius: BorderRadius::all(px(10)) }
        BackgroundColor(Color::NONE)
        on(activate)
    }
}

fn marker() -> impl Scene {
    bsn! {
        Node { width: px(MARK_WIDTH), flex_shrink: 0., align_items: AlignItems::Center, justify_content: JustifyContent::Center }
        Pickable::IGNORE
    }
}

fn header(group: &Group) -> impl Scene + use<> {
    let title = preview(&group.title);
    let count = group.tasks.len().to_string();
    // Only two edges are painted. Center their rotated bounds rather than the square.
    let shift = CHEVRON_SIZE * std::f32::consts::FRAC_1_SQRT_2 / 2.;
    let (angle, translation) = if group.collapsed {
        (-45., Val2::px(-shift, 0.))
    } else {
        (45., Val2::px(0., -shift))
    };
    let selected = group.selected.then_some(bsn! { Text("✦") @ink(GOLD, 16.) });
    let archived = group
        .archived
        .then_some(bsn! { Text("已归档") @ink(LILAC, 13.) });
    let color = if group.tasks.iter().any(Task::failed) {
        ROSE
    } else {
        GOLD
    };
    bsn! {
        Name("BackgroundSession") @button(Entry::Session(group.id), GROUP_HEIGHT, group.title.clone())
        Children [
            @marker()
            Children [
                Node { width: px(CHEVRON_SIZE), height: px(CHEVRON_SIZE),
                    border: UiRect::new(px(0),px(1.6),px(0),px(1.6)) }
                BorderColor::all(GOLD) UiTransform { rotation: Rot2::degrees(angle), translation } Pickable::IGNORE
            ]--
            @selected--
            Text({title.clone()}) @ink(CREAM, 17.) TextLayout { linebreak: LineBreak::NoWrap }
            Node { min_width: px(0), flex_grow: 1., overflow: Overflow::clip() }--
            @archived--
            Text({count.clone()}) @ink(color, 15.) Node { flex_shrink: 0. }
        ]
    }
}

fn preview(text: &str) -> String {
    short_line(text, PREVIEW_UNITS)
}

fn short_line(text: &str, limit: usize) -> String {
    let mut units = 0;
    let mut line = String::new();
    for c in text.trim().chars() {
        units += if c.is_ascii() { 1 } else { 2 };
        if units > limit || matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
            line.push('…');
            break;
        }
        line.push(c);
    }
    line
}

fn duration(seconds: u64) -> String {
    let minutes = seconds / 60;
    let seconds = seconds % 60;
    if minutes < 60 {
        format!("{minutes:02}:{seconds:02}")
    } else {
        format!("{}:{:02}:{seconds:02}", minutes / 60, minutes % 60)
    }
}

fn row(task: &Task, now: Instant) -> impl Scene + use<> {
    let outcome = task.finished.as_ref().map(|(outcome, _)| outcome);
    let (mark, color, state) = match outcome {
        None => ("✦", GOLD, "运行中"),
        Some(Outcome::Completed) => ("✓", MINT, "已完成"),
        Some(Outcome::Failed(_)) => ("×", ROSE, "失败"),
        Some(Outcome::Unconfirmed) => ("!", ROSE, "未确认"),
        Some(Outcome::Stopped) => ("–", LILAC, "已停止"),
    };
    let pulse = task.finished.is_none().then_some(bsn! { Pulse });
    let action = task.action;
    let detail = preview(&task.detail);
    let mut hint = short_line(task.intent.as_deref().unwrap_or(action), TOOLTIP_UNITS);
    if let Some(Outcome::Failed(reason)) = outcome {
        hint.push('\n');
        hint.push_str(&short_line(reason, TOOLTIP_UNITS));
    }
    let seconds = task.elapsed(now);
    let started = task.started;
    let clock = task
        .finished
        .is_none()
        .then_some(bsn! { template(move |_| Ok(TimerLabel { started, seconds })) });
    let elapsed = duration(seconds);
    let tooltip = TooltipContentFactory::new(move || {
        let content = hint.clone();
        bsn_list! {
            Text({content.clone()}) WidgetryText TextFont { font_size: FontSize::Px(15.) }
            TextLayout { linebreak: LineBreak::WordOrCharacter }
            Node { max_width: px(340) } Pickable::IGNORE
        }
    });
    bsn! {
        Name("BackgroundTask") @button(Entry::Task(task.id), TASK_HEIGHT, format!("{action} · {state}"))
        @WidgetryTooltip { @content: tooltip }
        Children [
            @marker() Children [ Text(mark) @ink(color, 20.) @pulse ]--
            Node { flex_direction: FlexDirection::Column, flex_grow: 1., min_width: px(0), row_gap: px(3), overflow: Overflow::clip() } Pickable::IGNORE
            Children [
                Node { align_items: AlignItems::Center, column_gap: px(12) } Pickable::IGNORE
                Children [
                    Text(action) @ink(LILAC, 16.) Node { flex_grow: 1. }--
                    Text(state) @ink(color, 14.)--
                    Text({elapsed.clone()}) @ink(CREAM, 15.) @clock
                ]--
                Text({detail.clone()}) @ink(LILAC.with_alpha(0.72), 14.)
                TextLayout { linebreak: LineBreak::NoWrap } Node { min_width: px(0), overflow: Overflow::clip() }
            ]
        ]
    }
}

fn activate(
    event: On<Activate>,
    entries: Query<&Entry>,
    mut board: ResMut<Board>,
    mut commands: Commands,
) {
    if !board.open {
        return;
    }
    match *entries
        .get(event.entity)
        .unwrap_or_else(|error| panic!("Missing background entry: {error}"))
    {
        Entry::Session(id) => board.fold(id),
        Entry::Task(id) => {
            if let Some((session, turn)) = board.target(id) {
                commands.queue(move |world: &mut World| {
                    agentelier_ui_chat_session::open_work_log(world, session, turn);
                });
            }
        }
    }
}

pub(super) fn acknowledge(
    window: Single<&Window, With<PrimaryWindow>>,
    mut board: ResMut<Board>,
    curtains: Query<&super::Curtain>,
    rows: Query<(
        &Entry,
        &ComputedNode,
        &UiGlobalTransform,
        &ComputedUiRenderTargetInfo,
        Option<&CalculatedClip>,
    )>,
) {
    if !window.visible || !board.open || !curtains.iter().any(|c| c.progress == 1.) {
        return;
    }
    // A folded group or a failure below the scroll viewport must survive closing the curtain.
    for task in board
        .bypass_change_detection()
        .groups
        .iter_mut()
        .flat_map(|g| &mut g.tasks)
        .filter(|t| t.failed() && !t.acknowledged)
    {
        task.acknowledged = rows.iter().any(|(entry, node, transform, target, clip)| {
            matches!(entry, Entry::Task(id) if *id == task.id)
                && agentelier_ui_runtime::viewport::intersects_view(
                    transform,
                    node.size(),
                    target.physical_size(),
                    clip,
                )
        });
    }
}

pub(super) fn refresh(
    board: Res<Board>,
    mut labels: Query<(&mut TimerLabel, &mut Text)>,
    mut marks: Query<&mut UiTransform, With<Pulse>>,
    mut entries: Query<(&Hovered, &mut BackgroundColor), (Changed<Hovered>, With<Entry>)>,
    time: Res<Time>,
) {
    if !board.open {
        return;
    }
    let now = Instant::now();
    for (mut timer, mut text) in &mut labels {
        let seconds = now.saturating_duration_since(timer.started).as_secs();
        if timer.seconds != seconds {
            timer.seconds = seconds;
            text.0 = duration(seconds);
        }
    }
    for mut transform in &mut marks {
        transform.scale = Vec2::splat(1. + 0.13 * (time.elapsed_secs() * 2.7).sin());
    }
    for (hover, mut color) in &mut entries {
        color.0 = if hover.0 {
            agentelier_ui_theme::HOVER.with_alpha(0.76)
        } else {
            Color::NONE
        };
    }
}
