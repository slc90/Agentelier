use agentelier_ui_assets as assets;
#[cfg(feature = "brp")]
use agentelier_ui_runtime::brp::{BrpError, Request, register_method};
use agentelier_ui_runtime::{AgentHostSystems, AppShutdownRequested, diagnostics};
use bevy::{
    ecs::error::{ErrorContext, FallbackErrorHandler},
    prelude::*,
    window::{PrimaryWindow, WindowCloseRequested},
};
use bevy_widgetry::{
    diagnostics::{ErrorFrame, bevy::WidgetryEcsError},
    tray::{
        TrayError, TrayFailure, TrayMenuEntry, TrayMenuIcon, WidgetryTrayMenu,
        WidgetryTrayMenuClick, WidgetryTrayPlugin, WidgetryTrayStatus,
    },
};
use tracing::{debug, error};

const POWER_OFF: &str = "power_off";

pub(crate) fn install(app: &mut App) {
    let tray = require(
        WidgetryTrayPlugin::new(assets::SYSTEM_TRAY_ICON, ""),
        "tray-icon.ico",
    );
    let power_off = require(
        TrayMenuIcon::from_png(assets::POWER_OFF_ICON),
        "power-off.png",
    );
    let menu = require(
        WidgetryTrayMenu::new(vec![TrayMenuEntry::icon(POWER_OFF, power_off)]),
        "power-off menu",
    );
    app.insert_resource(menu)
        .add_plugins(tray)
        .add_systems(PostStartup, verify_ready)
        .add_systems(
            Update,
            (shutdown_from_menu, shutdown_from_window).before(AgentHostSystems),
        );
    #[cfg(feature = "brp")]
    register_method(
        app,
        "tray_status",
        "Read the Windows system tray initialization state.",
        tray_status,
    );
}

fn require<T>(result: Result<T, TrayFailure>, resource: &str) -> T {
    result.unwrap_or_else(|failure| {
        let failure =
            failure.with_context(ErrorFrame::new("tray startup").field("resource", resource));
        diagnostics::startup(failure.into_bevy_error(), true);
        panic!("Unable to configure the Windows system tray: {resource}");
    })
}

fn verify_ready(
    status: Option<Res<WidgetryTrayStatus>>,
    mut error_handler: ResMut<FallbackErrorHandler>,
) {
    match status.as_deref() {
        Some(WidgetryTrayStatus::Ready) => {
            error_handler.0 = handle_runtime_error;
            debug!("Windows 系统托盘已就绪");
        }
        Some(WidgetryTrayStatus::Failed) => {
            panic!("Windows system tray initialization failed");
        }
        status => {
            error!(?status, "Windows 系统托盘初始化未发布最终状态");
            panic!("Windows system tray did not publish a final initialization state");
        }
    }
}

fn handle_runtime_error(error: BevyError, context: ErrorContext) {
    let tray_unavailable = error
        .downcast_ref::<WidgetryEcsError>()
        .is_some_and(|error| {
            error.diagnostics().any(|failure| {
                matches!(
                    failure
                        .source()
                        .and_then(|source| source.downcast_ref::<TrayError>()),
                    Some(
                        TrayError::Wake { .. }
                            | TrayError::MenuIconRgba { .. }
                            | TrayError::MenuProjection { .. }
                            | TrayError::Menu { .. }
                            | TrayError::Native { .. },
                    )
                )
            })
        });
    diagnostics::handler(error, context);
    assert!(!tray_unavailable, "Windows system tray is no longer usable");
}

fn shutdown_from_menu(
    mut clicks: MessageReader<WidgetryTrayMenuClick>,
    mut shutdown: MessageWriter<AppShutdownRequested>,
) {
    for click in clicks.read() {
        if click.id == POWER_OFF {
            shutdown.write(AppShutdownRequested::SystemTray);
        }
    }
}

fn shutdown_from_window(
    primary: Query<(), With<PrimaryWindow>>,
    mut closes: MessageReader<WindowCloseRequested>,
    mut shutdown: MessageWriter<AppShutdownRequested>,
) {
    for close in closes.read() {
        if primary.contains(close.window) {
            shutdown.write(AppShutdownRequested::MainWindow);
        }
    }
}

#[cfg(feature = "brp")]
fn tray_status(
    In(params): Request,
    status: Res<WidgetryTrayStatus>,
) -> Result<&'static str, BrpError> {
    params?;
    Ok(match *status {
        WidgetryTrayStatus::Initializing => "initializing",
        WidgetryTrayStatus::Ready => "ready",
        WidgetryTrayStatus::Failed => "failed",
    })
}
