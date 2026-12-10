#[cfg(feature = "brp")]
mod brp;
mod direct;
mod frame;
mod glyphs;
mod native;

use self::glyphs::{GlyphMaterial, Glyphs};
use agentelier_ui_assets as assets;
use agentelier_ui_shell::{SPLASH_MINT, WindowBackground, WorkspaceSidebar};
use bevy::{
    camera::RenderTarget,
    ecs::system::NonSendMarker,
    input_focus::{
        AutoFocus, InputFocus,
        tab_navigation::{TabGroup, TabIndex},
    },
    picking::{events::PointerClick, pointer::PointerButton},
    prelude::*,
    shader::Shader,
    sprite_render::Material2dPlugin,
    ui::{UiGlobalTransform, UiSystems},
    window::{PrimaryWindow, RequestRedraw, WindowLevel, WindowPosition, WindowRef},
    winit::WINIT_WINDOWS,
};
use bevy_widgetry::{
    scene::apply_scene,
    splash::{
        MainWindowReady, Splash, SplashCompleted, SplashFinished, SplashPlugin, SplashReady,
        SplashShown, SplashSystems,
    },
    window::prepare_native_window,
};
use tracing::{debug, info};
use winit::dpi::PhysicalPosition;

const PORTRAIT_SECONDS: f64 = 0.55;
const GLYPH_SECONDS: f64 = 0.80;
const REVEAL_SECONDS: f64 = 0.65;

pub(crate) struct StartupPresentationPlugin {
    pub(crate) skip_splash: bool,
    pub(crate) start_in_background: bool,
}

#[cfg(feature = "brp")]
#[derive(Resource)]
struct StartupCompleted;

#[derive(Component)]
pub(crate) struct MainWorkspace;

#[derive(Resource)]
struct StartupSplash {
    main: Entity,
    main_root: Entity,
    window: Entity,
    camera: Entity,
    root: Entity,
    input_barrier: Entity,
    image: Handle<Image>,
    shader: Handle<Shader>,
    glyph_shader: Handle<Shader>,
    glyphs: Glyphs,
    splash_ready: bool,
    main_ready: bool,
    playback: Playback,
    start_in_background: bool,
}

enum Playback {
    Preparing,
    Playing { started_at: f64 },
    WaitingForMain,
    WaitingForVisibleFrame,
    Revealing { started_at: f64 },
    Exposed,
    Skipping,
    Handoff,
}

impl Plugin for StartupPresentationPlugin {
    fn build(&self, app: &mut App) {
        let start_in_background = self.start_in_background;
        frame::install(app);
        #[cfg(feature = "brp")]
        brp::install(app);
        if self.skip_splash {
            direct::install(app, start_in_background);
            return;
        }
        app.add_plugins((SplashPlugin, Material2dPlugin::<GlyphMaterial>::default()))
            .add_systems(
                PostUpdate,
                (move |world: &mut World| start(world, start_in_background))
                    .after(UiSystems::Layout)
                    .run_if(run_once),
            )
            .add_systems(PostUpdate, prepare.after(UiSystems::Layout))
            .add_systems(
                PostUpdate,
                (align_windows, animate, advance_handoff)
                    .chain()
                    .after(SplashSystems::Geometry)
                    .before(SplashSystems::Presentation),
            )
            .add_observer(shown)
            .add_observer(completed);
    }
}

fn start(world: &mut World, start_in_background: bool) -> Result {
    let (main, primary) = world
        .query_filtered::<(Entity, &Window), With<PrimaryWindow>>()
        .single(world)
        .unwrap_or_else(|error| panic!("Missing primary window for Splash: {error}"));
    let size = primary.physical_size();
    let window = Splash::start(
        world,
        main,
        prepare_native_window(Window {
            title: "Agentelier Splash".into(),
            resolution: (size.x, size.y).into(),
            focused: false,
            skip_taskbar: true,
            window_level: if start_in_background {
                WindowLevel::AlwaysOnBottom
            } else {
                WindowLevel::Normal
            },
            ..default()
        }),
    )
    .map_err(|error| error.into_bevy_error())?;
    world
        .entity_mut(window)
        .insert(Name::new("StartupSplashWindow"));
    let camera = world
        .spawn((
            Name::new("StartupSplashCamera"),
            Camera2d,
            Msaa::Off,
            Camera {
                clear_color: ClearColorConfig::Custom(SPLASH_MINT),
                ..default()
            },
            RenderTarget::Window(WindowRef::Entity(window)),
        ))
        .id();
    let asset_server = world.resource::<AssetServer>();
    let image = asset_server.load(assets::main_window_background());
    let shader = asset_server.load(assets::window_background_shader());
    let glyph_shader = asset_server.load(assets::splash_glyph_shader());
    let material = world
        .resource_mut::<Assets<WindowBackground>>()
        .add(WindowBackground::splash(image.clone(), shader.clone()));
    let mut root = world.spawn_empty();
    apply_scene(
        &mut root,
        bsn! {
            Name("StartupSplash")
            UiTargetCamera(camera)
            Node { width: percent(100), height: percent(100) }
            MaterialNode::<WindowBackground>(material)
            template(|_| Ok(AccessibleLabel::new("跳过本次启动演出")))
            on(skip_on_click)
        },
    )
    .map_err(|error| error.into_bevy_error())?;
    let root = root.id();
    let main_root = world
        .query_filtered::<Entity, With<MainWorkspace>>()
        .single(world)
        .unwrap_or_else(|error| panic!("Missing startup workspace scene: {error}"));
    let input_barrier = block_workspace_input(world, main_root)?;
    let glyphs = Glyphs::attach(world, window, size);
    world.insert_resource(StartupSplash {
        main,
        main_root,
        window,
        camera,
        root,
        input_barrier,
        image,
        shader,
        glyph_shader,
        glyphs,
        splash_ready: false,
        main_ready: false,
        playback: Playback::Preparing,
        start_in_background,
    });
    debug!(?window, ?main, ?size, "已装配独立启动窗口");
    Ok(())
}

fn align_windows(world: &mut World) {
    let Some(startup) = world.get_resource::<StartupSplash>() else {
        return;
    };
    let window = startup.window;
    let position = WINIT_WINDOWS.with_borrow(|windows| {
        let main = windows.get_window(startup.main)?;
        let splash = windows.get_window(window)?;
        let client_origin = |window: &winit::window::Window| {
            window.inner_position().unwrap_or_else(|error| {
                panic!("Could not align startup window client area: {error}")
            })
        };
        let main_origin = client_origin(main);
        let splash_origin = client_origin(splash);
        let outer = splash
            .outer_position()
            .unwrap_or_else(|error| panic!("Could not read startup window position: {error}"));
        let position = PhysicalPosition::new(
            outer.x + main_origin.x - splash_origin.x,
            outer.y + main_origin.y - splash_origin.y,
        );
        if position != outer {
            splash.set_outer_position(position);
        }
        Some(WindowPosition::At(IVec2::new(position.x, position.y)))
    });
    if let Some(position) = position {
        world
            .get_mut::<Window>(window)
            .unwrap_or_else(|| panic!("Missing startup window {window}"))
            .position = position;
    }
}

fn block_workspace_input(world: &mut World, root: Entity) -> Result<Entity> {
    let camera = world
        .get::<UiTargetCamera>(root)
        .unwrap_or_else(|| panic!("Missing workspace camera for startup"))
        .0;
    let mut barrier = world.spawn_empty();
    apply_scene(
        &mut barrier,
        bsn! {
            Name("StartupInputBarrier")
            UiTargetCamera(camera)
            Node { width: percent(100), height: percent(100) }
            GlobalZIndex(i32::MAX)
            Pickable { should_block_lower: true, is_hoverable: false }
            template(|_| Ok(TabGroup::modal()))
            Children [TabIndex(0) AutoFocus]
        },
    )
    .map_err(|error| error.into_bevy_error())?;
    Ok(barrier.id())
}

fn prepare(
    mut startup: Option<ResMut<StartupSplash>>,
    assets: Res<AssetServer>,
    nodes: Query<&ComputedNode>,
    main: Query<&ComputedNode, With<MainWorkspace>>,
    mut commands: Commands,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    let Some(startup) = startup.as_deref_mut() else {
        return;
    };
    redraw.write(RequestRedraw);
    if !assets.is_loaded_with_dependencies(startup.image.id())
        || !assets.is_loaded_with_dependencies(startup.shader.id())
        || !assets.is_loaded_with_dependencies(startup.glyph_shader.id())
    {
        return;
    }
    let splash = startup.window;
    if !startup.splash_ready && nodes.get(startup.root).is_ok_and(|node| !node.is_empty()) {
        startup.splash_ready = true;
        commands.trigger(SplashReady { splash });
    }
    if !startup.main_ready && main.single().is_ok_and(|node| !node.is_empty()) {
        startup.main_ready = true;
        commands.trigger(MainWindowReady { splash });
    }
}

fn shown(
    event: On<SplashShown>,
    mut startup: ResMut<StartupSplash>,
    time: Res<Time>,
    _main_thread: NonSendMarker,
) {
    assert_eq!(startup.window, event.splash);
    if !startup.start_in_background {
        native::focus(event.splash);
    }
    startup.playback = Playback::Playing {
        started_at: time.elapsed_secs_f64(),
    };
    debug!(splash = ?event.splash, main = ?event.main, "启动窗口首帧已显示");
}

fn skip_on_click(mut event: On<PointerClick>, mut startup: ResMut<StartupSplash>) {
    if event.button != PointerButton::Primary
        || matches!(
            startup.playback,
            Playback::Preparing | Playback::Skipping | Playback::Handoff
        )
    {
        return;
    }
    event.propagate(false);
    startup.playback = Playback::Skipping;
    info!(splash = ?startup.window, "已请求跳过本次启动演出");
}

fn animate(
    mut startup: Option<ResMut<StartupSplash>>,
    time: Res<Time>,
    nodes: Query<&MaterialNode<WindowBackground>>,
    mut materials: ResMut<Assets<WindowBackground>>,
    mut glyph_materials: ResMut<Assets<GlyphMaterial>>,
    images: Res<Assets<Image>>,
    mut cameras: Query<&mut Camera>,
) {
    let Some(startup) = startup.as_deref_mut() else {
        return;
    };
    let Playback::Playing { started_at } = startup.playback else {
        return;
    };
    let elapsed = time.elapsed_secs_f64() - started_at;
    let progress = (elapsed / PORTRAIT_SECONDS).clamp(0.0, 1.0);
    let node = nodes
        .get(startup.root)
        .unwrap_or_else(|error| panic!("Missing startup background node: {error}"));
    materials
        .get_mut(&node.0)
        .unwrap_or_else(|| panic!("Missing startup background material"))
        .set_portrait_progress(progress as f32);
    let image_size = images
        .get(&startup.image)
        .unwrap_or_else(|| panic!("Missing startup background image"))
        .size()
        .as_vec2();
    let glyph_progress = ((elapsed - PORTRAIT_SECONDS) / GLYPH_SECONDS).clamp(0.0, 1.0);
    startup
        .glyphs
        .animate(&mut glyph_materials, image_size, glyph_progress as f32);
    if glyph_progress >= 1.0 {
        cameras
            .get_mut(startup.glyphs.camera)
            .unwrap_or_else(|error| panic!("Missing glyph camera: {error}"))
            .is_active = false;
        startup.playback = Playback::WaitingForMain;
        debug!(splash = ?startup.window, "启动字形已收束，等待工作区首帧");
    }
}

fn advance_handoff(world: &mut World) {
    if !world.contains_resource::<StartupSplash>() {
        return;
    }
    world.resource_scope(|world, mut startup: Mut<StartupSplash>| {
        let main = startup.main;
        let splash = startup.window;
        let now = world.resource::<Time>().elapsed_secs_f64();
        match startup.playback {
            Playback::Preparing | Playback::Playing { .. } => {
                if startup.main_ready {
                    frame::ready(world, main, startup.main_root);
                }
            }
            Playback::WaitingForMain => {
                if startup.main_ready && frame::ready(world, main, startup.main_root) {
                    native::show(world, main, native::Placement::BehindSplash(splash));
                    startup.playback = Playback::WaitingForVisibleFrame;
                    frame::ready(world, main, startup.main_root);
                    debug!(?splash, ?main, "主窗口已有有效帧，已在启动窗口后方显示");
                }
            }
            Playback::WaitingForVisibleFrame => {
                if frame::ready(world, main, startup.main_root) {
                    let splash_focused = native::verify_overlap(world, main, splash);
                    world
                        .get_mut::<Camera>(startup.camera)
                        .unwrap_or_else(|| panic!("Missing Splash camera"))
                        .clear_color = ClearColorConfig::Custom(Color::NONE);
                    startup.playback = Playback::Revealing { started_at: now };
                    debug!(
                        ?splash,
                        ?main,
                        splash_focused,
                        "主窗口可见帧已呈现，开始揭开工作区"
                    );
                }
            }
            Playback::Revealing { started_at } => {
                let progress = ((now - started_at) / REVEAL_SECONDS).clamp(0.0, 1.0);
                reveal_workspace(world, &startup, progress as f32);
                if progress >= 1.0 {
                    startup.playback = Playback::Exposed;
                    frame::ready(world, splash, startup.root);
                }
            }
            Playback::Exposed => {
                if frame::ready(world, splash, startup.root) {
                    finish(world, &mut startup);
                    debug!(?splash, ?main, "工作区已完整显露，交付主窗口交互");
                }
            }
            Playback::Skipping => {
                if startup.start_in_background {
                    if !startup.main_ready || !frame::ready(world, main, startup.main_root) {
                        return;
                    }
                    if !workspace_visible(world, main) {
                        native::show(world, main, native::Placement::BehindSplash(splash));
                        frame::ready(world, main, startup.main_root);
                        return;
                    }
                }
                finish(world, &mut startup);
            }
            Playback::Handoff => {}
        }
    });
}

fn workspace_visible(world: &World, main: Entity) -> bool {
    world
        .get::<Window>(main)
        .unwrap_or_else(|| panic!("Missing startup workspace window {main}"))
        .visible
}

fn finish(world: &mut World, startup: &mut StartupSplash) {
    let StartupSplash {
        window: splash,
        main,
        ..
    } = *startup;
    if workspace_visible(world, main) {
        native::enable_main(world, main);
    }
    frame::clear(world);
    startup.playback = Playback::Handoff;
    if startup.start_in_background {
        world.commands().queue(move |world: &mut World| {
            Splash::cancel(world, splash)
                .unwrap_or_else(|error| panic!("Could not close background Splash: {error}"));
            world.trigger(SplashCompleted { splash, main });
        });
    } else {
        world.commands().trigger(SplashFinished { splash });
    }
}

fn reveal_workspace(world: &mut World, startup: &StartupSplash, progress: f32) {
    let (sidebar, transform) = world
        .query_filtered::<(&ComputedNode, &UiGlobalTransform), With<WorkspaceSidebar>>()
        .single(world)
        .unwrap_or_else(|error| panic!("Missing startup sidebar geometry: {error}"));
    let right = transform.translation.x + sidebar.size().x * 0.5;
    let workspace_width = world
        .get::<ComputedNode>(startup.main_root)
        .unwrap_or_else(|| panic!("Missing startup workspace layout"))
        .size()
        .x;
    let split = right / workspace_width;
    let material = world
        .get::<MaterialNode<WindowBackground>>(startup.root)
        .unwrap_or_else(|| panic!("Missing Splash material node"))
        .0
        .clone();
    world
        .resource_mut::<Assets<WindowBackground>>()
        .get_mut(&material)
        .unwrap_or_else(|| panic!("Missing workspace reveal material"))
        .reveal_workspace(progress, split);
}

fn completed(event: On<SplashCompleted>, startup: Res<StartupSplash>, mut commands: Commands) {
    assert_eq!(event.splash, startup.window);
    commands.entity(startup.root).despawn();
    commands.entity(startup.camera).despawn();
    commands.entity(startup.glyphs.camera).despawn();
    let input_barrier = startup.input_barrier;
    commands.queue(move |world: &mut World| unblock_workspace_input(world, input_barrier));
    commands.remove_resource::<StartupSplash>();
    debug!(main = ?event.main, "主窗口有效帧已显示，启动窗口已回收");
}

fn unblock_workspace_input(world: &mut World, input_barrier: Entity) {
    world.resource_mut::<InputFocus>().clear();
    world.despawn(input_barrier);
    #[cfg(feature = "brp")]
    world.insert_resource(StartupCompleted);
}
