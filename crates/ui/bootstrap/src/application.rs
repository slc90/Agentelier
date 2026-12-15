use crate::splash;
use agentelier_ui_agent_host::{AgentHostPlugin, AgentHostSystems};
use agentelier_ui_assets as assets;
use agentelier_ui_avatar::{AvatarPlugin, title_avatar};
use agentelier_ui_circle_button::{CircleButtonPlugin, circle_button, circle_icon_button};
use agentelier_ui_config::load_config;
use agentelier_ui_login::{LoginUiPlugin, login_entry};
use agentelier_ui_mcp_window::{McpWindowPlugin, OpenMcp};
use agentelier_ui_memory_window::{MemoryWindowPlugin, OpenMemory};
use agentelier_ui_model_controls::ModelControlsPlugin;
#[cfg(feature = "brp")]
use agentelier_ui_runtime::brp::{BrpEntity, BrpRegistrationPlugin, track_named_entities};
use agentelier_ui_runtime::diagnostics;
use agentelier_ui_settings::{OpenSettings, SettingsPlugin};
use agentelier_ui_shell::{ShellPlugin, main_window, primary_window};
use agentelier_ui_skills_window::{OpenSkills, SkillsWindowPlugin};
use agentelier_ui_workspace_art::{PortraitTarget, WorkspaceArt, WorkspaceArtPlugin};
use bevy::log::LogPlugin;
use bevy::ui_widgets::Activate;
use bevy::window::{ExitCondition, PrimaryWindow, RawHandleWrapper};
use bevy::winit::{WINIT_WINDOWS, WinitSettings};
use bevy::{prelude::*, render::RenderPlugin, tasks::block_on};
#[cfg(feature = "brp")]
use bevy_brp_runtime::BrpRuntimePlugin;
use bevy_widgetry::app_logging::{AppLogging, LoggingGuard};
use bevy_widgetry::scene::WidgetrySceneCommandsExt;
use bevy_widgetry::ui_scale::{WidgetryUiScale, WidgetryUiScalePlugin};
use bevy_widgetry::window::WidgetryWindowPlugin;
use tracing::debug;
use winit::dpi::{LogicalPosition, PhysicalSize};

const LOGIN_AVATAR_SIZE: u32 = 24;
const SETTINGS_GEAR_SIZE: u32 = 20;
const SKILLS_ICON_SIZE: u32 = 20;
const MCP_ICON_SIZE: u32 = 20;
const MEMORY_ICON_SIZE: u32 = 20;
const TITLE_GAP: f32 = 8.0;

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
    let data_root = executable.with_file_name("data");
    let logging = AppLogging::new(executable.with_file_name("logs"))
        .map_err(|failure| failure.into_bevy_error())?;
    let mut app = App::new();
    app.set_error_handler(diagnostics::handler);
    *guard = Some(logging.install(&mut app));
    app.add_plugins(crate::logging::plugin());
    *logging_ready = true;

    let lumi_space = data_root.join("lumi_space");
    std::fs::create_dir_all(&lumi_space).unwrap_or_else(|error| {
        panic!(
            "Failed to create Lumi workspace at {}: {error}",
            lumi_space.display()
        )
    });

    let loaded = load_config(executable.with_file_name("config").join("config.ron"));
    let skip_splash = loaded.config.skip_startup_splash();
    app.insert_resource(
        WidgetryUiScale::new(loaded.config.scale_factor())
            .map_err(|failure| failure.into_bevy_error())?,
    )
    .add_plugins(WidgetryUiScalePlugin);
    app.insert_resource(WinitSettings::desktop_app());

    #[cfg(feature = "brp")]
    let brp_ports = loaded.config.brp_ports();
    #[cfg(feature = "brp")]
    let start_in_background = brp_ports.is_some()
        && !std::env::var_os("BRP_EXTRAS_WINDOW_FOCUSED").is_some_and(|value| value == "true");
    #[cfg(not(feature = "brp"))]
    let start_in_background = false;
    app.add_plugins(
        DefaultPlugins
            .build()
            .disable::<LogPlugin>()
            .set(assets::asset_plugin())
            .set(WindowPlugin {
                primary_window: Some(primary_window()),
                close_when_requested: false,
                exit_condition: ExitCondition::DontExit,
                ..default()
            })
            .set(RenderPlugin {
                render_creation: block_on(crate::renderer::create())?,
                ..default()
            }),
    );
    app.add_observer(apply_initial_ime);
    assets::install(&mut app);
    crate::renderer::font_atlases::install(&mut app);
    crate::renderer::on_demand::install(&mut app);
    app.add_plugins(
        agentelier_ui_assistant_animation::AssistantAnimationPlugin::new(
            assets::assistant_avatar(),
            (
                assets::assistant_reply_atlas(),
                assets::assistant_reply_motion(),
            ),
            (
                assets::assistant_failure_atlas(),
                assets::assistant_failure_motion(),
            ),
            (
                assets::assistant_compaction_atlas(),
                assets::assistant_compaction_motion(),
            ),
            (
                assets::assistant_tool_atlas(),
                assets::assistant_tool_motion(),
            ),
            (
                assets::assistant_reconnect_atlas(),
                assets::assistant_reconnect_motion(),
            ),
        ),
    );
    app.add_plugins(assets::main_window_icon().map_err(|failure| failure.into_bevy_error())?);
    #[cfg(feature = "brp")]
    if let Some((main_port, render_port)) = brp_ports {
        app.add_plugins((
            BrpRuntimePlugin::with_ports(main_port, render_port),
            BrpRegistrationPlugin,
        ));
        if start_in_background {
            app.insert_resource(agentelier_ui_runtime::brp::BackgroundWindows);
        }
        crate::window_placement::register(&mut app);
        track_named_entities(
            &mut app,
            "main",
            &[
                ("SettingsEntry", "settings.entry"),
                ("SkillsEntry", "skills.entry"),
                ("McpEntry", "mcp.entry"),
                ("MemoryEntry", "memory.entry"),
                ("CodexUpdateIndicator", "codex.update"),
            ],
        );
        track_named_entities(
            &mut app,
            "chat",
            &[("NewChat", "new"), ("ChatArea", "area")],
        );
    }
    app.add_plugins(agentelier_ui_system_tray::SystemTrayPlugin::new(
        assets::SYSTEM_TRAY_ICON,
        assets::POWER_OFF_ICON,
    ));
    let sessions = agentelier_ui_chat_session::SessionDirectoryPlugin::new(&data_root);
    let agent_host = AgentHostPlugin::new(
        lumi_space,
        sessions.session_store(),
        sessions.project_store(),
    );
    app.insert_resource(loaded.config)
        .insert_resource(loaded.file)
        .add_plugins((
            agentelier_ui_theme::ThemePlugin,
            agentelier_ui_cursor::CursorPlugin {
                point: assets::default_cursor(),
                clickable: assets::pointer_cursor(),
                text: assets::text_cursor(),
                grab: assets::grab_cursor(),
                grabbing: assets::grabbing_cursor(),
            },
            ShellPlugin,
            WorkspaceArtPlugin(assets::watercolor_assistant()),
            CircleButtonPlugin,
            agentelier_ui_sprite_animation::SpriteAnimationPlugin,
            WidgetryWindowPlugin,
        ))
        .add_plugins((
            agent_host,
            LoginUiPlugin,
            AvatarPlugin::new(&data_root, assets::user_avatar()),
            ModelControlsPlugin::new(assets::fast_icon(false), assets::fast_icon(true)),
            SettingsPlugin,
            SkillsWindowPlugin,
            agentelier_ui_archive_window::ArchiveWindowPlugin,
            agentelier_ui_navigation_naming::NamingPlugin,
            agentelier_ui_navigation_delete_confirmation::DeleteConfirmationPlugin,
            agentelier_ui_navigation_project_directory::ProjectDirectoryPlugin,
        ))
        .add_plugins((
            McpWindowPlugin,
            MemoryWindowPlugin,
            agentelier_ui_chat_activity::ChatActivityPlugin,
            sessions,
            agentelier_ui_chat_composer::ComposerPlugin,
            agentelier_ui_chat_microphone::MicrophonePlugin,
            agentelier_ui_portrait::PortraitPlugin,
            agentelier_ui_chat_transcript::TranscriptPlugin,
            agentelier_ui_navigation_sidebar::SidebarPlugin,
            agentelier_ui_navigation_sessions::SessionsPlugin,
            agentelier_ui_navigation_projects::ProjectsPlugin,
        ))
        .add_plugins(splash::StartupPresentationPlugin {
            skip_splash,
            start_in_background,
        })
        .add_systems(Startup, setup)
        .add_systems(Update, crate::codex_update::animate.after(AgentHostSystems));
    crate::background::install(&mut app);
    debug!("应用装配完成，进入主循环");
    crate::renderer::fonts::install(&mut app);
    Ok(app.run())
}

// Widgetry can focus an editor before its native window exists.
// Bevy 0.20.1 caches the initial IME state without applying it to Winit, then sends only changes.
fn apply_initial_ime(event: On<Add<RawHandleWrapper>>, windows: Query<&Window>) {
    let entity = event.entity;
    let Ok(window) = windows.get(entity) else {
        return;
    };
    if !window.ime_enabled {
        return;
    }
    WINIT_WINDOWS.with_borrow(|native_windows| {
        let native = native_windows
            .get_window(entity)
            .unwrap_or_else(|| panic!("Missing native window {entity} for IME initialization"));
        let position = window.ime_position;
        // Match the physical cursor area used by bevy_winit for subsequent updates.
        const CURSOR_AREA: PhysicalSize<u32> = PhysicalSize::new(10, 10);
        native.set_ime_allowed(true);
        native.set_ime_cursor_area(LogicalPosition::new(position.x, position.y), CURSOR_AREA);
        debug!(?entity, ?position, "已为新窗口同步输入法初始状态");
    });
}

fn setup(
    mut commands: Commands,
    primary_window: Query<Entity, With<PrimaryWindow>>,
    asset_server: Res<AssetServer>,
    portrait: Res<PortraitTarget>,
    #[cfg(feature = "brp")] config: Res<agentelier_ui_config::AppConfig>,
) -> Result {
    let target = primary_window.single().map_err(diagnostics::operation)?;
    let camera = commands.spawn(Camera2d).id();
    let art = WorkspaceArt {
        image: asset_server
            .load_builder()
            .with_settings(crate::renderer::background_settings)
            .load(assets::main_window_background()),
        shader: asset_server.load(assets::window_background_shader()),
    };
    let workspace = splash::MainWorkspace {
        image: art.image.id(),
        portrait: portrait.model_id(),
        shader: art.shader.id(),
    };
    let scene = bsn! {
        @main_window(
            target,
            camera,
            asset_server.load(assets::hide_portrait()),
            Box::new(bsn_list! {
                @login_entry(circle_button(bsn_list! { @title_avatar(assets::user_avatar(), LOGIN_AVATAR_SIZE) }))--
                @settings_entry()--
                @skills_entry()--
                @mcp_entry()--
                @memory_entry()--
                @crate::codex_update::scene()--
                @crate::background::scene()
            }),
            Box::new(crate::workspace::chat_sidebar(
                assets::add_icon(),
                assets::open_folder_icon(),
            )),
            Box::new(crate::workspace::chat_area())
        )
        @agentelier_ui_workspace_art::surface(art)
    };
    let mut root = commands.spawn_scene_with_error_handler(scene);
    root.insert(workspace);
    #[cfg(feature = "brp")]
    if config.brp_ports().is_some() {
        root.insert(BrpEntity::new("main", "window.root"));
        commands
            .entity(target)
            .insert(BrpEntity::new("main", "window.native"));
        commands
            .entity(camera)
            .insert(BrpEntity::new("main", "window.camera"));
    }
    Ok(())
}

fn settings_entry() -> impl Scene {
    bsn! {
        Name("SettingsEntry")
        @circle_icon_button(assets::settings_gear(), SETTINGS_GEAR_SIZE)
        template(|_| Ok(AccessibleLabel::new("设置")))
        Node { margin: UiRect::right(px(TITLE_GAP)) }
        on(|_: On<Activate>, mut commands: Commands| {
            commands.trigger(OpenSettings);
        })
    }
}

fn mcp_entry() -> impl Scene {
    bsn! {
        Name("McpEntry")
        @circle_icon_button(assets::mcp_icon(), MCP_ICON_SIZE)
        template(|_| Ok(AccessibleLabel::new("MCP")))
        Node { margin: UiRect::right(px(TITLE_GAP)) }
        on(|_: On<Activate>, mut commands: Commands| { commands.trigger(OpenMcp); })
    }
}

fn memory_entry() -> impl Scene {
    bsn! {
        Name("MemoryEntry")
        @circle_icon_button(assets::memory_icon(), MEMORY_ICON_SIZE)
        template(|_| Ok(AccessibleLabel::new("长期记忆")))
        on(|_: On<Activate>, mut commands: Commands| { commands.trigger(OpenMemory); })
    }
}

fn skills_entry() -> impl Scene {
    bsn! {
        Name("SkillsEntry")
        @circle_icon_button(assets::skill_icon(), SKILLS_ICON_SIZE)
        template(|_| Ok(AccessibleLabel::new("Skills")))
        Node { margin: UiRect::right(px(TITLE_GAP)) }
        on(|_: On<Activate>, mut commands: Commands| {
            commands.trigger(OpenSkills);
        })
    }
}
