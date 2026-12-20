use agentelier_bridge_connection::CodexUsageWindow;
use agentelier_ui_agent_host::CodexUsageCache;
use agentelier_ui_chat_session::{CacheTokens, Chat, ContextTokens, InputCache, StatusReport};
use agentelier_ui_theme::{DIVIDER, WORKSPACE};
use bevy::{prelude::*, text::LineBreak, ui::UiSystems};
use bevy_widgetry::text::{
    WidgetryText, WidgetryTextColorOverrides, WidgetryTextStateColorOverrides,
};
use time::{OffsetDateTime, UtcOffset};

const CARD_WIDTH: f32 = 400.0;
const CARD_PADDING: f32 = 14.0;
const CARD_RADIUS: f32 = 8.0;
const METER_GAP: f32 = 15.0;
const DETAIL_GAP: f32 = 5.0;
const TRACK_HEIGHT: f32 = 7.0;
const TRACK: Color = agentelier_ui_theme::DIVIDER;
const CONTEXT_FILL: Color = agentelier_ui_theme::FOCUS;
const QUOTA_FILL: Color = Color::srgb_u8(143, 218, 190);
const LABEL_INK: Color = agentelier_ui_theme::TEXT;
const DETAIL_INK: Color = agentelier_ui_theme::MUTED;
const LABEL_SIZE: f32 = 17.0;
const DETAIL_SIZE: f32 = 14.0;
const WHOLE_PERCENT: f32 = 100.0;

#[derive(Component, FromTemplate)]
struct StatusCard {
    context: Entity,
    input_cache: Entity,
    five_hour: Entity,
    week: Entity,
    usage_hint: Entity,
}

#[derive(Component, FromTemplate)]
struct Meter {
    summary: Entity,
    detail: Entity,
    fill: Entity,
}

struct Reading {
    summary: String,
    detail: String,
    percent: Option<f32>,
}

pub(super) fn install(app: &mut App) {
    app.add_systems(PostUpdate, render.before(UiSystems::Prepare));
    #[cfg(feature = "brp")]
    debug::install(app);
}

pub(super) fn scene() -> impl Scene {
    bsn! {
        Name("ChatStatusCard")
        StatusCard { context: #Context, input_cache: #InputCache, five_hour: #FiveHour, week: #Week, usage_hint: #Hint }
        BackgroundColor(WORKSPACE) BorderColor::all(DIVIDER)
        @agentelier_ui_theme::surface(agentelier_ui_theme::Wash::Paper)
        Node {
            display: Display::None, width: px(CARD_WIDTH), max_width: percent(100),
            flex_direction: FlexDirection::Column, align_self: AlignSelf::Start,
            padding: UiRect::all(px(CARD_PADDING)), row_gap: px(METER_GAP),
            border: UiRect::all(px(1)), border_radius: BorderRadius::all(px(CARD_RADIUS)),
        }
        Children [
            #Context @meter("ChatStatusContext", "上下文", CONTEXT_FILL)--
            #InputCache @meter("ChatStatusInputCache", "会话缓存命中率", CONTEXT_FILL)--
            #FiveHour @meter("ChatStatusFiveHour", "5 小时额度", QUOTA_FILL)--
            #Week @meter("ChatStatusWeek", "周额度", QUOTA_FILL)--
            #Hint Name("ChatStatusQuotaHint") Text("") @status_text(DETAIL_INK, DETAIL_SIZE)
                Node { display: Display::None }
        ]
    }
}

fn meter(name: &'static str, label: &'static str, color: Color) -> impl Scene {
    let rounded = BorderRadius::all(px(TRACK_HEIGHT / 2.0));
    bsn! {
        Name(name) Meter { summary: #Summary, detail: #Detail, fill: #Fill }
        Node { display: Display::None, flex_direction: FlexDirection::Column, row_gap: px(DETAIL_GAP) }
        Children [
            Node { align_items: AlignItems::Center, justify_content: JustifyContent::SpaceBetween, column_gap: px(DETAIL_GAP) }
            Children [
                Text(label) @status_text(LABEL_INK, LABEL_SIZE)--
                #Summary Text("") @status_text(color, LABEL_SIZE)
                    TextLayout { justify: bevy::text::Justify::Right }
            ]--
            BackgroundColor(TRACK) Pickable::IGNORE
            Node { height: px(TRACK_HEIGHT), border_radius: rounded, overflow: Overflow::clip() }
            Children [
                #Fill BackgroundColor(color) Pickable::IGNORE
                Node { width: percent(0), height: percent(100), border_radius: rounded }
            ]--
            #Detail Text("") @status_text(DETAIL_INK, DETAIL_SIZE)
        ]
    }
}

fn status_text(color: Color, size: f32) -> impl Scene {
    let colors = WidgetryTextColorOverrides {
        normal: WidgetryTextStateColorOverrides {
            foreground: Some(color),
        },
        ..default()
    };
    bsn! {
        @WidgetryText { @colors: colors }
        TextFont { font_size: FontSize::Px(size) } Pickable::IGNORE
        TextLayout { linebreak: LineBreak::WordOrCharacter }
    }
}

fn render(
    chat: Res<Chat>,
    cache: Res<CodexUsageCache>,
    mut cards: Query<(Ref<StatusCard>, &mut Node)>,
    mut meters: Query<(&Meter, &mut Node), Without<StatusCard>>,
    mut parts: Query<&mut Node, (Without<StatusCard>, Without<Meter>)>,
    mut texts: Query<&mut Text>,
) {
    for (card, mut node) in &mut cards {
        let quota_changed =
            cache.is_changed() && chat.status().is_some_and(StatusReport::shows_codex_usage);
        if !card.is_added() && !chat.is_changed() && !quota_changed {
            continue;
        }
        let Some(report) = chat.status() else {
            node.map_unchanged(|node| &mut node.display)
                .set_if_neq(Display::None);
            continue;
        };
        node.reborrow()
            .map_unchanged(|node| &mut node.display)
            .set_if_neq(Display::Flex);
        let quota = report
            .shows_codex_usage()
            .then(|| cache.snapshot().unwrap_or_default());
        let hint = quota
            .filter(|usage| usage.five_hour.is_none() && usage.week.is_none())
            .map(|_| {
                if cache.is_refreshing() {
                    "额度  正在查询…".to_owned()
                } else {
                    "额度  暂无读数".to_owned()
                }
            });
        for (entity, reading) in [
            (card.context, Some(context_reading(report))),
            (card.input_cache, cache_reading(&report.input_cache)),
            (
                card.five_hour,
                quota.and_then(|usage| usage.five_hour).map(usage_reading),
            ),
            (
                card.week,
                quota.and_then(|usage| usage.week).map(usage_reading),
            ),
        ] {
            let (meter, row) = meters
                .get_mut(entity)
                .unwrap_or_else(|error| panic!("Missing chat status meter {entity}: {error}"));
            let display = shown(reading.is_some());
            row.map_unchanged(|node| &mut node.display)
                .set_if_neq(display);
            let Some(reading) = reading else { continue };
            let fill = reading.percent.unwrap_or_default().min(WHOLE_PERCENT);
            parts
                .get_mut(meter.fill)
                .unwrap_or_else(|error| panic!("Missing chat status meter fill: {error}"))
                .map_unchanged(|node| &mut node.width)
                .set_if_neq(percent(fill));
            parts
                .get_mut(meter.detail)
                .unwrap_or_else(|error| panic!("Missing chat status meter detail: {error}"))
                .map_unchanged(|node| &mut node.display)
                .set_if_neq(shown(!reading.detail.is_empty()));
            set_text(&mut texts, meter.summary, reading.summary);
            set_text(&mut texts, meter.detail, reading.detail);
        }
        parts
            .get_mut(card.usage_hint)
            .unwrap_or_else(|error| panic!("Missing chat status quota hint: {error}"))
            .map_unchanged(|node| &mut node.display)
            .set_if_neq(shown(hint.is_some()));
        set_text(&mut texts, card.usage_hint, hint.unwrap_or_default());
    }
}

fn shown(visible: bool) -> Display {
    if visible {
        Display::Flex
    } else {
        Display::None
    }
}

fn set_text(texts: &mut Query<&mut Text>, entity: Entity, value: String) {
    texts
        .get_mut(entity)
        .unwrap_or_else(|error| panic!("Missing chat status text {entity}: {error}"))
        .map_unchanged(|text| &mut text.0)
        .set_if_neq(value);
}

fn context_reading(report: &StatusReport) -> Reading {
    let unavailable = match report.tokens {
        ContextTokens::Current(used) | ContextTokens::LastRequest(used) => {
            let used_label = token_count(used);
            let (summary, mut detail, percent) = match report.effective_capacity {
                Some(capacity) if capacity > 0 => {
                    let percent = (used as f64 / capacity as f64 * f64::from(WHOLE_PERCENT)) as f32;
                    (
                        format!("已用 {percent:.1}%"),
                        format!("{used_label} / {} Token", token_count(capacity)),
                        Some(percent),
                    )
                }
                _ => (format!("已用 {used_label} Token"), String::new(), None),
            };
            if matches!(report.tokens, ContextTokens::LastRequest(_)) {
                if !detail.is_empty() {
                    detail.push_str(" · ");
                }
                detail.push_str("上次请求");
            }
            return Reading {
                summary,
                detail,
                percent,
            };
        }
        ContextTokens::Draft => "尚未开始会话",
        ContextTokens::Unavailable => "暂无用量",
    };
    Reading {
        summary: unavailable.to_owned(),
        detail: report
            .effective_capacity
            .map(|capacity| format!("有效容量 {} Token", token_count(capacity)))
            .unwrap_or_default(),
        percent: None,
    }
}

fn token_count(count: u64) -> String {
    const GROUP_SIZE: usize = 3;
    let digits = count.to_string();
    let mut formatted = String::with_capacity(digits.len() + (digits.len() - 1) / GROUP_SIZE);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(GROUP_SIZE) {
            formatted.push(',');
        }
        formatted.push(digit);
    }
    formatted
}

fn cache_reading(cache: &InputCache) -> Option<Reading> {
    if cache.samples == 0 {
        return None;
    }
    let percent = |tokens: &CacheTokens| {
        (tokens.cached as f64 / tokens.input as f64 * f64::from(WHOLE_PERCENT)) as f32
    };
    let counts = |tokens: &CacheTokens| {
        format!(
            "{} / {} Token",
            token_count(tokens.cached),
            token_count(tokens.input)
        )
    };
    let coverage = if cache.samples == cache.requests {
        format!("{} 次请求", cache.samples)
    } else {
        format!("已统计 {}/{} 次请求", cache.samples, cache.requests)
    };
    let last = match &cache.last {
        Some(tokens) => format!("{:.1}% · {}", percent(tokens), counts(tokens)),
        None => "暂无读数".to_owned(),
    };
    let session = percent(&cache.session);
    Some(Reading {
        summary: format!("{session:.1}%"),
        detail: format!("{coverage} · {}\n上次请求 {last}", counts(&cache.session)),
        percent: Some(session),
    })
}

fn usage_reading(window: CodexUsageWindow) -> Reading {
    Reading {
        summary: format!("剩余 {}%", window.remaining_percent),
        detail: window.reset_at_unix.map(reset_label).unwrap_or_default(),
        percent: Some(window.remaining_percent as f32),
    }
}

fn reset_label(unix: i64) -> String {
    let Ok(reset) = OffsetDateTime::from_unix_timestamp(unix) else {
        return String::new();
    };
    let (reset, zone) = match UtcOffset::local_offset_at(reset) {
        Ok(offset) => (reset.to_offset(offset), ""),
        Err(_) => (reset, " UTC"),
    };
    let month = reset.month() as u8;
    let (day, hour, minute) = (reset.day(), reset.hour(), reset.minute());
    format!("{month:02}-{day:02} {hour:02}:{minute:02}{zone} 重置")
}

#[cfg(feature = "brp")]
mod debug {
    use super::*;
    use agentelier_ui_runtime::brp::{BrpError, Request, register_method, track_named_entities};
    use schemars::JsonSchema;
    use serde::Serialize;

    #[derive(Serialize, JsonSchema)]
    struct View {
        visible: bool,
        context: Option<MeterView>,
        input_cache: Option<MeterView>,
        five_hour: Option<MeterView>,
        week: Option<MeterView>,
        usage_hint: Option<String>,
        usage_operation: Option<u64>,
        usage_loading: bool,
        usage_cached: bool,
    }

    #[derive(Serialize, JsonSchema)]
    struct MeterView {
        summary: String,
        detail: Option<String>,
        fill_percent: f32,
    }

    pub(super) fn install(app: &mut App) {
        track_named_entities(
            app,
            "chat",
            &[
                ("ChatStatusCard", "status"),
                ("ChatStatusContext", "status.context"),
                ("ChatStatusInputCache", "status.input_cache"),
                ("ChatStatusFiveHour", "status.five_hour"),
                ("ChatStatusWeek", "status.week"),
                ("ChatStatusQuotaHint", "status.quota_hint"),
            ],
        );
        register_method(
            app,
            "chat_status_report",
            "Read visible chat status meters and the independent Codex quota cache and refresh state.",
            report,
        );
    }

    fn report(
        In(params): Request,
        cards: Query<(&StatusCard, &Node)>,
        meters: Query<(&Meter, &Node)>,
        rows: Query<(&Text, &Node)>,
        nodes: Query<&Node>,
        cache: Res<CodexUsageCache>,
    ) -> Result<View, BrpError> {
        params?;
        let card = cards
            .single()
            .ok()
            .filter(|(_, node)| node.display != Display::None)
            .map(|(card, _)| card);
        let text = |entity| {
            let (value, node) = rows
                .get(entity)
                .unwrap_or_else(|error| panic!("Missing chat status row {entity}: {error}"));
            (node.display != Display::None).then(|| value.0.clone())
        };
        let reading = |entity| {
            let (meter, node) = meters
                .get(entity)
                .unwrap_or_else(|error| panic!("Missing chat status meter {entity}: {error}"));
            if node.display == Display::None {
                return None;
            }
            let fill = nodes
                .get(meter.fill)
                .unwrap_or_else(|error| panic!("Missing chat status meter fill: {error}"));
            let Val::Percent(fill_percent) = fill.width else {
                panic!("Status meter widths must use percentages");
            };
            Some(MeterView {
                summary: text(meter.summary)
                    .unwrap_or_else(|| panic!("Missing chat status meter summary")),
                detail: text(meter.detail),
                fill_percent,
            })
        };
        let (usage_operation, usage_loading) = cache.query_info();
        Ok(View {
            visible: card.is_some(),
            context: card.and_then(|card| reading(card.context)),
            input_cache: card.and_then(|card| reading(card.input_cache)),
            five_hour: card.and_then(|card| reading(card.five_hour)),
            week: card.and_then(|card| reading(card.week)),
            usage_hint: card.and_then(|card| text(card.usage_hint)),
            usage_operation,
            usage_loading,
            usage_cached: cache.snapshot().is_some(),
        })
    }
}
