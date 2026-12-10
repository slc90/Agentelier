use agentelier_ui_assets as assets;
use agentelier_ui_shell::WindowBackground;
use bevy::{
    camera::RenderTarget,
    input_focus::{
        AutoFocus, InputFocus,
        tab_navigation::{TabGroup, TabIndex},
    },
    prelude::*,
    shader::Shader,
    ui::UiSystems,
    window::{PrimaryWindow, RequestRedraw, WindowLevel, WindowRef},
};
use bevy_widgetry::{
    scene::apply_scene,
    splash::{
        MainWindowReady, Splash, SplashCompleted, SplashFinished, SplashPlugin, SplashReady,
        SplashShown,
    },
    window::prepare_native_window,
};
use tracing::debug;

pub(crate) struct StartupSplashPlugin {
    pub(crate) start_in_background: bool,
}

#[derive(Component)]
pub(crate) struct MainWorkspace;

#[derive(Resource)]
struct StartupSplash {
    window: Entity,
    camera: Entity,
    root: Entity,
    input_barrier: Entity,
    image: Handle<Image>,
    shader: Handle<Shader>,
    splash_ready: bool,
    main_ready: bool,
}

impl Plugin for StartupSplashPlugin {
    fn build(&self, app: &mut App) {
        let start_in_background = self.start_in_background;
        app.add_plugins(SplashPlugin)
            .add_systems(
                PostUpdate,
                (move |world: &mut World| start(world, start_in_background))
                    .after(UiSystems::Layout)
                    .run_if(run_once),
            )
            .add_systems(PostUpdate, prepare.after(UiSystems::Layout))
            .add_observer(shown)
            .add_observer(completed);
        #[cfg(feature = "brp")]
        agentelier_ui_runtime::brp::track_named_entities(
            app,
            "splash",
            &[
                ("StartupSplashWindow", "window.native"),
                ("StartupSplashCamera", "window.camera"),
                ("StartupSplash", "window.root"),
            ],
        );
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
            Camera {
                clear_color: ClearColorConfig::Custom(agentelier_ui_theme::WORKSPACE),
                ..default()
            },
            RenderTarget::Window(WindowRef::Entity(window)),
        ))
        .id();
    let asset_server = world.resource::<AssetServer>();
    let image = asset_server.load(assets::main_window_background());
    let shader = asset_server.load(assets::window_background_shader());
    let material = world
        .resource_mut::<Assets<WindowBackground>>()
        .add(WindowBackground::new(image.clone(), shader.clone()));
    let mut root = world.spawn_empty();
    apply_scene(
        &mut root,
        bsn! {
            Name("StartupSplash")
            UiTargetCamera(camera)
            Node { width: percent(100), height: percent(100) }
            MaterialNode::<WindowBackground>(material)
        },
    )
    .map_err(|error| error.into_bevy_error())?;
    let root = root.id();
    let input_barrier = block_workspace_input(world)?;
    world.insert_resource(StartupSplash {
        window,
        camera,
        root,
        input_barrier,
        image,
        shader,
        splash_ready: false,
        main_ready: false,
    });
    debug!(?window, ?main, ?size, "已装配独立启动窗口");
    Ok(())
}

fn block_workspace_input(world: &mut World) -> Result<Entity> {
    let camera = world
        .query_filtered::<&UiTargetCamera, With<MainWorkspace>>()
        .single(world)
        .unwrap_or_else(|error| panic!("Missing workspace camera for startup: {error}"))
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

fn shown(event: On<SplashShown>, mut commands: Commands) {
    debug!(splash = ?event.splash, main = ?event.main, "启动窗口首帧已显示");
    commands.trigger(SplashFinished {
        splash: event.splash,
    });
}

fn completed(
    event: On<SplashCompleted>,
    startup: Res<StartupSplash>,
    mut focus: ResMut<InputFocus>,
    mut commands: Commands,
) {
    assert_eq!(event.splash, startup.window);
    commands.entity(startup.root).despawn();
    commands.entity(startup.camera).despawn();
    commands.entity(startup.input_barrier).despawn();
    focus.clear();
    commands.remove_resource::<StartupSplash>();
    debug!(main = ?event.main, "主窗口有效帧已显示，启动窗口已回收");
}
