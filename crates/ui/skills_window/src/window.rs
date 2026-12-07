use crate::OpenSkills;
use agentelier_bridge_connection::{SkillCatalog, SkillEntry};
use agentelier_ui_agent_host::AgentHost;
use agentelier_ui_runtime::window::{
    FIXED_WINDOW_CONTROLS, FinishWindowClosing, WindowClosePhase, fixed_window,
};
use agentelier_ui_theme::{DIVIDER, danger_text_colors};
use bevy::{
    prelude::*,
    text::{FontWeight, LineBreak},
    window::{CursorSystems, MonitorSelection, WindowCloseRequested, WindowPosition},
    winit::WINIT_WINDOWS,
};
use bevy_widgetry::{
    scene::{WidgetrySceneCommandsExt, spawn_scene},
    scroll_area::WidgetryScrollArea,
    text::WidgetryText,
    window::{
        WidgetryWindowBackground, WidgetryWindowTitle, owned_widgetry_window,
        widgetry_window_target,
    },
};
use std::io;

#[cfg(feature = "brp")]
mod brp;

const WINDOW_SIZE: (u32, u32) = (760, 520);
const PADDING: f32 = 20.0;
const ENTRY_GAP: f32 = 16.0;
const ENTRY_PADDING: f32 = 12.0;
const TITLE_GAP: f32 = 4.0;
const NAME_SIZE: f32 = 19.0;

#[derive(Component)]
struct SkillsWindow;

#[derive(Component)]
struct ContentRevision(Option<u64>);

pub(super) fn install(app: &mut App) {
    app.add_observer(open_window)
        .add_systems(Update, refresh_open_window)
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
        .query_filtered::<Entity, With<SkillsWindow>>()
        .iter(world)
        .next()
}

fn open_window(_: On<OpenSkills>, mut commands: Commands) {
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
    let host = world.resource::<AgentHost>();
    let revision = host.skills_revision();
    let catalog = read_catalog(host);
    spawn_scene(world, window(catalog, revision))
        .unwrap_or_else(|error| panic!("Cannot open the Skills window: {error}"));
    tracing::info!("已打开 Skills 窗口");
    true
}

fn read_catalog(host: &AgentHost) -> io::Result<SkillCatalog> {
    let catalog = host.skill_catalog();
    if let Err(error) = &catalog {
        tracing::error!(%error, "读取 Skills 窗口目录失败");
    }
    catalog
}

fn refresh_open_window(
    host: Res<AgentHost>,
    mut windows: Query<(Entity, &mut ContentRevision)>,
    mut commands: Commands,
) {
    let (Some(revision), Ok((content, mut shown))) = (host.skills_revision(), windows.single_mut())
    else {
        return;
    };
    if shown.0 == Some(revision) {
        return;
    }
    shown.0 = Some(revision);
    let catalog = read_catalog(&host);
    commands.entity(content).despawn_children();
    commands
        .spawn_scene_with_error_handler(contents(catalog))
        .insert(ChildOf(content));
}

fn window(catalog: io::Result<SkillCatalog>, revision: Option<u64>) -> impl Scene {
    bsn! {
        Name("SkillsWindow")
        template(|_| Ok(SkillsWindow))
        @owned_widgetry_window(
            fixed_window(Window {
                title: "Skills".into(),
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
                template(move |_| Ok(ContentRevision(revision)))
                Node { width: percent(100), height: percent(100) }
                Children [@contents(catalog)]
            }
        )
    }
}

fn contents(catalog: io::Result<SkillCatalog>) -> impl Scene {
    let children = match catalog {
        Ok(catalog) if catalog.entries().is_empty() => vec![Box::new(bsn! {
            Name("SkillsEmpty")
            @line("暂无 Skill".to_owned(), false)
        }) as Box<dyn Scene>],
        Ok(catalog) => catalog
            .entries()
            .iter()
            .map(|entry| Box::new(row(entry)) as Box<dyn Scene>)
            .collect(),
        Err(error) => vec![Box::new(bsn! {
            Name("SkillsError")
            @line(error.to_string(), true)
        }) as Box<dyn Scene>],
    };
    bsn! {
        Node { width: percent(100), height: percent(100), padding: UiRect::all(px(PADDING)),
            flex_direction: FlexDirection::Column }
        Children [
            Name("SkillsScroll")
            @WidgetryScrollArea { @children: bsn_list! {
                Name("SkillsResults")
                Node { width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column,
                    row_gap: px(ENTRY_GAP), flex_shrink: 0.0 }
                Children [{children}]
            } }
            Node { flex_grow: 1.0, min_height: px(0) }
        ]
    }
}

fn row(entry: &SkillEntry) -> impl Scene + use<> {
    let name = entry.display_name().into_owned();
    let invalid = !entry.diagnostics.is_empty();
    let detail = if invalid {
        entry
            .diagnostics
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        entry
            .description
            .clone()
            .unwrap_or_else(|| panic!("Missing description for Skill {name}"))
    };
    let row = bsn! {
        Node { width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column,
            row_gap: px(TITLE_GAP), flex_shrink: 0.0,
            padding: UiRect::all(px(ENTRY_PADDING)), border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(6)) }
        template(|_| Ok(BorderColor::all(DIVIDER)))
        Children [
            @line(name, invalid)
            TextFont { font_size: NAME_SIZE, weight: FontWeight::SEMIBOLD }--
            @line(detail, invalid)
        ]
    };
    #[cfg(feature = "brp")]
    let row = {
        let address = brp::row_address(&entry.directory);
        bsn! { @{row} template(move |_| Ok(address.clone())) }
    };
    row
}

fn line(text: String, invalid: bool) -> impl Scene {
    let colors = if invalid {
        danger_text_colors()
    } else {
        default()
    };
    bsn! {
        Text({text.clone()}) @WidgetryText { @colors: colors }
        TextLayout { linebreak: LineBreak::WordOrCharacter }
        Node { width: percent(100), min_width: px(0) }
    }
}

fn on_native_close(
    mut requests: MessageReader<WindowCloseRequested>,
    roots: Query<Entity, With<SkillsWindow>>,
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
    tracing::info!("已请求关闭 Skills 窗口");
    true
}
