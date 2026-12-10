use super::{Playback, StartupCompleted, StartupSplash, direct::DirectStartup};
use agentelier_ui_runtime::brp::{BrpError, Request, register_method, track_named_entities};
use bevy::{prelude::*, window::PrimaryWindow};
use schemars::JsonSchema;
use serde::Serialize;

pub(super) fn install(app: &mut App) {
    track_named_entities(
        app,
        "splash",
        &[
            ("StartupSplashWindow", "window.native"),
            ("StartupSplashCamera", "window.camera"),
            ("StartupSplash", "window.root"),
        ],
    );
    register_method(
        app,
        "startup_state",
        "Read startup playback, window visibility and focus.",
        state,
    );
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Phase {
    Preparing,
    Portrait,
    Glyphs,
    WaitingForMain,
    WaitingForVisibleFrame,
    Revealing,
    Exposed,
    Skipping,
    Handoff,
    Interactive,
}

#[derive(Serialize, JsonSchema)]
struct WindowState {
    entity: u64,
    visible: bool,
    focused: bool,
}

impl WindowState {
    fn new(entity: Entity, window: &Window) -> Self {
        Self {
            entity: entity.to_bits(),
            visible: window.visible,
            focused: window.focused,
        }
    }
}

#[derive(Serialize, JsonSchema)]
struct StartupState {
    phase: Phase,
    main: WindowState,
    splash: Option<WindowState>,
}

fn state(
    In(params): Request,
    startup: Option<Res<StartupSplash>>,
    direct: Option<Res<DirectStartup>>,
    completed: Option<Res<StartupCompleted>>,
    main: Single<(Entity, &Window), With<PrimaryWindow>>,
    windows: Query<&Window>,
    time: Res<Time>,
) -> Result<StartupState, BrpError> {
    params?;
    let (entity, window) = *main;
    let main = WindowState::new(entity, window);
    let Some(startup) = startup else {
        let phase = if completed.is_some() {
            Phase::Interactive
        } else if direct.is_some() {
            if main.visible {
                Phase::WaitingForVisibleFrame
            } else {
                Phase::WaitingForMain
            }
        } else {
            Phase::Preparing
        };
        return Ok(StartupState {
            phase,
            main,
            splash: None,
        });
    };
    let phase = match startup.playback {
        Playback::Preparing => Phase::Preparing,
        Playback::Playing { started_at } => {
            if time.elapsed_secs_f64() - started_at < super::PORTRAIT_SECONDS {
                Phase::Portrait
            } else {
                Phase::Glyphs
            }
        }
        Playback::WaitingForMain => Phase::WaitingForMain,
        Playback::WaitingForVisibleFrame => Phase::WaitingForVisibleFrame,
        Playback::Revealing { .. } => Phase::Revealing,
        Playback::Exposed => Phase::Exposed,
        Playback::Skipping => Phase::Skipping,
        Playback::Handoff => Phase::Handoff,
    };
    let splash = windows
        .get(startup.window)
        .ok()
        .map(|window| WindowState::new(startup.window, window));
    Ok(StartupState {
        phase,
        main,
        splash,
    })
}
