use crate::OpenMemory;
use agentelier_bridge_connection::{MemoryEntry, MemoryTopic, MemoryWiki};
use agentelier_ui_agent_host::AgentHost;
use agentelier_ui_runtime::window::{
    FIXED_WINDOW_CONTROLS, FinishWindowClosing, WindowClosePhase, fixed_window,
};
use agentelier_ui_theme::{
    DIVIDER, FOCUS, SIDEBAR, WORKSPACE, danger_text_colors, secondary_button_color_overrides,
};
use bevy::{
    prelude::*,
    text::{FontWeight, LineBreak},
    ui_widgets::Activate,
    window::{CursorSystems, MonitorSelection, WindowCloseRequested, WindowPosition},
    winit::WINIT_WINDOWS,
};
use bevy_widgetry::{
    button::{WidgetryButton, WidgetryButtonColorOverrides},
    scene::spawn_scene,
    scroll_area::WidgetryScrollArea,
    text::WidgetryText,
    window::{
        WidgetryWindowBackground, WidgetryWindowTitle, owned_widgetry_window,
        widgetry_window_target,
    },
};

#[cfg(feature = "brp")]
mod brp;

const WINDOW_SIZE: (u32, u32) = (880, 560);
const NAVIGATION_WIDTH: f32 = 210.0;
const PADDING: f32 = 20.0;
const NAVIGATION_PADDING: f32 = 12.0;
const ARTICLE_GAP: f32 = 18.0;
const TEXT_GAP: f32 = 8.0;
const CARD_GAP: f32 = 16.0;
const CARD_PADDING: f32 = 12.0;
const CARD_TEXT_GAP: f32 = 4.0;
const TOPIC_SIZE: f32 = 24.0;
const CARD_TITLE_SIZE: f32 = 19.0;
const ENTRY_SIZE: f32 = 17.0;

#[derive(Component)]
struct MemoryWindow;

#[derive(Component)]
struct NavigationMount;

#[derive(Component)]
struct ArticleMount;

#[derive(Component, Default)]
struct Browser {
    snapshot: Option<Result<MemoryWiki, String>>,
    selected: Option<String>,
}

#[derive(Component)]
struct TopicButton(String);

pub(super) fn install(app: &mut App) {
    app.add_observer(open_window)
        .add_systems(Update, refresh)
        .add_systems(
            Last,
            on_native_close
                .after(CursorSystems::Update)
                .before(FinishWindowClosing),
        );
    #[cfg(feature = "brp")]
    brp::install(app);
}

fn root(world: &mut World) -> Option<Entity> {
    world
        .query_filtered::<Entity, With<MemoryWindow>>()
        .iter(world)
        .next()
}

fn open_window(_: On<OpenMemory>, mut commands: Commands) {
    commands.queue(|world: &mut World| {
        open(world);
    });
}

fn open(world: &mut World) -> bool {
    if world.resource::<AgentHost>().is_closing() {
        return false;
    }
    if let Some(root) = root(world) {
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
        .unwrap_or_else(|error| panic!("Cannot open long-term memory: {error}"));
    refresh(world);
    tracing::info!("已打开长期记忆窗口");
    true
}

fn window() -> impl Scene {
    bsn! {
        Name("MemoryWindow")
        template(|_| Ok(MemoryWindow))
        @owned_widgetry_window(
            fixed_window(Window {
                title: "长期记忆".into(),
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
            bsn_list! { @browser() }
        )
    }
}

fn browser() -> impl Scene {
    bsn! {
        Name("MemoryBrowser")
        template(|_| Ok(Browser::default()))
        Node { width: percent(100), height: percent(100), min_height: px(0) }
        Children [
            Name("MemoryNavigationScroll")
            @WidgetryScrollArea { @children: bsn_list! {
                Name("MemoryTopics")
                template(|_| Ok(NavigationMount))
                Node { width: percent(100), flex_shrink: 0.0, flex_direction: FlexDirection::Column,
                    row_gap: px(TEXT_GAP), padding: UiRect::all(px(NAVIGATION_PADDING)) }
            } }
            Node { width: px(NAVIGATION_WIDTH), min_height: px(0), flex_shrink: 0.0,
                border: UiRect::right(px(1)) }
            BackgroundColor(SIDEBAR)
            template(|_| Ok(BorderColor::all(DIVIDER)))--
            Name("MemoryArticleScroll")
            @WidgetryScrollArea { @children: bsn_list! {
                Name("MemoryArticle")
                template(|_| Ok(ArticleMount))
                Node { width: percent(100), min_width: px(0), flex_shrink: 0.0,
                    flex_direction: FlexDirection::Column, row_gap: px(ARTICLE_GAP),
                    padding: UiRect::all(px(PADDING)) }
            } }
            Node { flex_grow: 1.0, min_width: px(0), min_height: px(0) }
        ]
    }
}

fn refresh(world: &mut World) {
    let (Ok(browser), Ok(navigation), Ok(article)) = (
        world
            .query_filtered::<Entity, With<Browser>>()
            .single(world),
        world
            .query_filtered::<Entity, With<NavigationMount>>()
            .single(world),
        world
            .query_filtered::<Entity, With<ArticleMount>>()
            .single(world),
    ) else {
        return;
    };
    let host = world.resource::<AgentHost>();
    if host.is_closing() {
        return;
    }
    let next = host.active_memory().map_err(|error| error.to_string());
    let (navigation_changed, rows, detail) = {
        let mut current = world
            .get_mut::<Browser>(browser)
            .unwrap_or_else(|| panic!("Memory view lost its state"));
        let visible_unchanged = match (&current.snapshot, &next) {
            (Some(Ok(previous)), Ok(next)) => previous.topics == next.topics,
            (Some(Err(previous)), Err(next)) => previous == next,
            _ => false,
        };
        if visible_unchanged {
            return;
        }
        let previous_topics = current
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.as_ref().ok())
            .map(topic_names)
            .unwrap_or_default();
        let topics = next.as_ref().map(topic_names).unwrap_or_default();
        let navigation_changed = previous_topics != topics;
        if current
            .selected
            .as_ref()
            .is_none_or(|selected| !topics.iter().any(|(id, _)| id == selected))
        {
            current.selected = topics.first().map(|(id, _)| id.clone());
        }
        let rows = topics
            .into_iter()
            .map(|(id, title)| {
                let selected = current.selected.as_ref() == Some(&id);
                Box::new(topic_button(id, title, selected)) as Box<dyn Scene>
            })
            .collect::<Vec<_>>();
        let detail = article_scene(&next, current.selected.as_deref());
        current.snapshot = Some(next);
        (navigation_changed, rows, detail)
    };
    if navigation_changed {
        replace(
            world,
            navigation,
            bsn! { Node { width: percent(100), flex_direction: FlexDirection::Column, row_gap: px(TEXT_GAP) } Children [{rows}] },
        );
    }
    replace(world, article, detail);
}

fn topic_names(wiki: &MemoryWiki) -> Vec<(String, String)> {
    wiki.topics
        .iter()
        .map(|(id, topic)| (id.clone(), topic.title.clone()))
        .collect()
}

fn replace(world: &mut World, parent: Entity, scene: impl Scene) {
    world.entity_mut(parent).despawn_children();
    let child = spawn_scene(world, scene)
        .unwrap_or_else(|error| panic!("Cannot render long-term memory: {error}"));
    world.entity_mut(child).insert(ChildOf(parent));
}

fn select(world: &mut World, id: &str) -> bool {
    let (Ok(browser), Ok(article)) = (
        world
            .query_filtered::<Entity, With<Browser>>()
            .single(world),
        world
            .query_filtered::<Entity, With<ArticleMount>>()
            .single(world),
    ) else {
        return false;
    };
    let detail = {
        let mut state = world
            .get_mut::<Browser>(browser)
            .unwrap_or_else(|| panic!("Memory view lost its state"));
        if state.selected.as_deref() == Some(id)
            || !state
                .snapshot
                .as_ref()
                .and_then(|snapshot| snapshot.as_ref().ok())
                .is_some_and(|wiki| wiki.topics.contains_key(id))
        {
            return false;
        }
        state.selected = Some(id.to_owned());
        article_scene(
            state
                .snapshot
                .as_ref()
                .unwrap_or_else(|| panic!("Memory selection requires a snapshot")),
            Some(id),
        )
    };
    let mut query = world.query::<(Entity, &TopicButton)>();
    let buttons: Vec<_> = query
        .iter(world)
        .map(|(entity, topic)| (entity, topic.0 == id))
        .collect();
    for (entity, selected) in buttons {
        WidgetryButtonColorOverrides::set_in_world(world, entity, topic_colors(selected))
            .unwrap_or_else(|error| panic!("Cannot highlight memory topic: {error}"));
    }
    replace(world, article, detail);
    true
}

fn topic_button(id: String, title: String, selected: bool) -> impl Scene {
    let key = id.clone();
    #[cfg(feature = "brp")]
    let address = brp::topic_address(&id);
    let row = bsn! {
        @WidgetryButton {
            @colors: {topic_colors(selected)},
            @children: {Some(Box::new(bsn_list! { @line(title, ENTRY_SIZE, FontWeight::MEDIUM, false) }) as Box<dyn SceneList>)}
        }
        template(move |_| Ok(TopicButton(id.clone())))
        Node { width: percent(100), min_height: px(40), padding: UiRect::axes(px(NAVIGATION_PADDING), px(TEXT_GAP)),
            justify_content: JustifyContent::FlexStart, border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(6)) }
        on(move |_: On<Activate>, mut commands: Commands| {
            let key = key.clone();
            commands.queue(move |world: &mut World| { select(world, &key); });
        })
    };
    #[cfg(feature = "brp")]
    let row = bsn! { @{row} template(move |_| Ok(address.clone())) };
    row
}

fn topic_colors(selected: bool) -> WidgetryButtonColorOverrides {
    let mut colors = secondary_button_color_overrides();
    colors.normal.background = Some(if selected { WORKSPACE } else { Color::NONE });
    colors.normal.border = Some(if selected { FOCUS } else { Color::NONE });
    if selected {
        colors.hovered.border = Some(FOCUS);
        colors.pressed.border = Some(FOCUS);
    }
    colors
}

fn article_scene(
    snapshot: &Result<MemoryWiki, String>,
    selected: Option<&str>,
) -> impl Scene + use<> {
    let body: Box<dyn Scene> = match (snapshot, selected) {
        (Ok(wiki), Some(id)) => Box::new(topic_article(&wiki.topics[id])),
        (Ok(_), None) => Box::new(
            bsn! { Name("MemoryEmpty") @line("暂无生效记忆".to_owned(), ENTRY_SIZE, FontWeight::NORMAL, false) },
        ),
        (Err(error), _) => Box::new(
            bsn! { Name("MemoryError") @line(format!("无法读取长期记忆。{error}"), ENTRY_SIZE, FontWeight::NORMAL, true) },
        ),
    };
    bsn! { @{body} }
}

fn topic_article(topic: &MemoryTopic) -> impl Scene + use<> {
    let title = topic.title.clone();
    let summary = topic.summary.clone();
    #[cfg(feature = "brp")]
    let cards = topic.entries.iter().map(|(id, entry)| {
        let address = brp::entry_address(id.to_string());
        let card = entry_card(entry);
        bsn! { @{card} template(move |_| Ok(address.clone())) }
    });
    #[cfg(not(feature = "brp"))]
    let cards = topic.entries.values().map(entry_card);
    let items: Vec<_> = cards.map(|card| Box::new(card) as Box<dyn Scene>).collect();
    bsn! {
        Node { width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column,
            row_gap: px(ARTICLE_GAP) }
        Children [
            Node { flex_direction: FlexDirection::Column, row_gap: px(TEXT_GAP) }
            Children [
                Name("MemoryTopicTitle") @line(title, TOPIC_SIZE, FontWeight::SEMIBOLD, false)--
                Name("MemoryTopicSummary") @line(summary, ENTRY_SIZE, FontWeight::NORMAL, false)
            ]--
            Name("MemoryEntries")
            Node { width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column,
                row_gap: px(CARD_GAP), flex_shrink: 0.0 }
            Children [{items}]
        ]
    }
}

fn entry_card(entry: &MemoryEntry) -> impl Scene + use<> {
    let title = entry.content.title.clone();
    let body = entry.content.body.clone();
    let situation = format!("适用情境　{}", entry.content.situation);
    bsn! {
        Node { width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column,
            row_gap: px(CARD_TEXT_GAP), flex_shrink: 0.0,
            padding: UiRect::all(px(CARD_PADDING)), border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(6)) }
        template(|_| Ok(BorderColor::all(DIVIDER)))
        Children [
            @line(title, CARD_TITLE_SIZE, FontWeight::SEMIBOLD, false)--
            @line(body, ENTRY_SIZE, FontWeight::NORMAL, false)--
            @line(situation, ENTRY_SIZE, FontWeight::NORMAL, false)
        ]
    }
}

fn line(text: String, size: f32, weight: FontWeight, error: bool) -> impl Scene {
    let colors = if error {
        danger_text_colors()
    } else {
        default()
    };
    bsn! {
        Text({text.clone()}) @WidgetryText { @colors: colors }
        TextFont { font_size: size, weight }
        TextLayout { linebreak: LineBreak::WordOrCharacter }
        Node { width: percent(100), min_width: px(0) }
        Pickable::IGNORE
    }
}

fn on_native_close(
    mut requests: MessageReader<WindowCloseRequested>,
    roots: Query<Entity, With<MemoryWindow>>,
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
    tracing::info!("已请求关闭长期记忆窗口");
    true
}
