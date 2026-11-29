use crate::{
    assets, background::WindowBackground, circle_button, settings, theme, window_startup,
    workspace::workspace,
};
use agentelier_ui_login::{LoginUiPlugin, login_entry};
use agentelier_ui_runtime::window::FIXED_WINDOW_CONTROLS;
use agentelier_ui_runtime::{AgentHostPlugin, diagnostics, load_config};
use bevy::input_focus::tab_navigation::TabGroup;
use bevy::log::LogPlugin;
use bevy::window::PrimaryWindow;
use bevy::winit::WinitSettings;
use bevy::{prelude::*, render::RenderPlugin, tasks::block_on};
use bevy_brp_runtime::BrpRuntimePlugin;
use bevy_widgetry::app_logging::{AppLogging, LoggingGuard, log_plugin};
use bevy_widgetry::scene::WidgetrySceneCommandsExt;
use bevy_widgetry::ui_scale::{WidgetryUiScale, WidgetryUiScalePlugin};
use bevy_widgetry::window::{
    WidgetryWindowBackground, WidgetryWindowPlugin, transparent_render_creation, widgetry_window,
};
use tracing::debug;

const LOGIN_AVATAR_SIZE: u32 = 24;

pub fn run() -> std::process::ExitCode {
    let mut logging_ready = false;
    let mut guard: Option<LoggingGuard> = None;
    let result = run_app(&mut logging_ready, &mut guard);
    let mut exit = match result {
        Ok(exit) => exit,
        Err(error) => {
            diagnostics::startup(error, logging_ready);
            AppExit::error()
        }
    };
    if let Some(guard) = guard
        && let Err(failure) = guard.finish()
    {
        diagnostics::logging_shutdown(&failure);
        exit = AppExit::error();
    }
    match exit {
        AppExit::Success => std::process::ExitCode::SUCCESS,
        AppExit::Error(code) => std::process::ExitCode::from(code.get()),
    }
}

fn run_app(logging_ready: &mut bool, guard: &mut Option<LoggingGuard>) -> Result<AppExit> {
    let executable = std::env::current_exe().map_err(diagnostics::operation)?;
    let logging = AppLogging::new(executable.with_file_name("logs"))
        .map_err(|failure| failure.into_bevy_error())?;
    let mut app = App::new();
    app.set_error_handler(diagnostics::handler);
    *guard = Some(logging.install(&mut app));
    app.add_plugins(log_plugin());
    *logging_ready = true;

    let loaded = load_config(executable.with_file_name("config").join("config.ron"));
    app.insert_resource(
        WidgetryUiScale::new(loaded.config.scale_factor())
            .map_err(|failure| failure.into_bevy_error())?,
    )
    .add_plugins(WidgetryUiScalePlugin);
    app.insert_resource(WinitSettings::desktop_app());

    let start_in_background = window_startup::requested_background_start();
    app.add_plugins(
        DefaultPlugins
            .build()
            .disable::<LogPlugin>()
            .set(assets::asset_plugin())
            .set(WindowPlugin {
                primary_window: Some(window_startup::primary_window(start_in_background)),
                close_when_requested: false,
                ..default()
            })
            .set(RenderPlugin {
                render_creation: block_on(transparent_render_creation())
                    .map_err(|failure| failure.into_bevy_error())?,
                ..default()
            }),
    );
    assets::install(&mut app);
    app.add_plugins(UiMaterialPlugin::<WindowBackground>::default());
    if start_in_background {
        app.add_systems(Startup, window_startup::show_in_background);
    }
    if let Some((main_port, render_port)) = loaded.config.brp_ports() {
        app.add_plugins(BrpRuntimePlugin::with_ports(main_port, render_port));
    }
    theme::install(&mut app);
    app.insert_resource(loaded.config)
        .insert_resource(loaded.file)
        .add_plugins((WidgetryWindowPlugin, AgentHostPlugin, LoginUiPlugin))
        .add_systems(Startup, setup);
    circle_button::install(&mut app);
    settings::install(&mut app);
    debug!("应用装配完成，进入主循环");
    Ok(app.run())
}

fn setup(
    mut commands: Commands,
    primary_window: Query<Entity, With<PrimaryWindow>>,
    asset_server: Res<AssetServer>,
    mut backgrounds: ResMut<Assets<WindowBackground>>,
) -> Result {
    let target = primary_window.single().map_err(diagnostics::operation)?;
    let camera = commands.spawn(Camera2d).id();
    let background = backgrounds.add(WindowBackground::new(&asset_server));
    commands.spawn_scene_with_error_handler(bsn! {
        @widgetry_window(
            target,
            camera,
            FIXED_WINDOW_CONTROLS,
            WidgetryWindowBackground::Theme,
            theme::main_window_colors(),
            bsn_list! {
                @login_entry(circle_button::button(bsn_list! {
                    @circle_button::icon(assets::user_avatar(), LOGIN_AVATAR_SIZE)
                }))--
                @settings::entry()--
                bevy_widgetry::window::WidgetryWindowTitle
                bevy_widgetry::text::WidgetryText
                template(|_| Ok(Pickable::IGNORE))
            },
            bsn_list! {
                @workspace(bsn_list! {}, bsn_list! {})
            }
        )
        template(|_| Ok(TabGroup::new(0)))
        template(move |_| Ok(MaterialNode(background.clone())))
    });
    Ok(())
}
