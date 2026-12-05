use super::{SpriteAnimation, Transport};
use agentelier_ui_runtime::brp::{BrpError, Request, register_method};
use bevy::{prelude::*, window::RequestRedraw};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub(super) fn install(app: &mut App) {
    register_method(
        app,
        "sprite_animation_control",
        "Read or control a mounted sprite animation. Supports state, pause, resume, stop, and speed.",
        control,
    );
}

#[derive(Deserialize, JsonSchema)]
struct Control {
    entity: u64,
    action: Action,
}

#[derive(Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    State,
    Pause,
    Resume,
    Stop,
    Speed { multiplier: f32 },
}

#[derive(Serialize, JsonSchema)]
struct State {
    frame: Option<usize>,
    elapsed_seconds: f64,
    speed: f32,
    mode: &'static str,
}

fn control(
    In(params): Request<Control>,
    mut sprites: Query<&mut SpriteAnimation>,
    mut redraw: MessageWriter<RequestRedraw>,
) -> Result<Option<State>, BrpError> {
    let Control { entity, action } = params?;
    let Some(entity) = Entity::try_from_bits(entity) else {
        return Ok(None);
    };
    let Ok(mut player) = sprites.get_mut(entity) else {
        return Ok(None);
    };
    match action {
        Action::State => {}
        Action::Pause => player.set_paused(true),
        Action::Resume => player.set_paused(false),
        Action::Stop => player.stop(),
        Action::Speed { multiplier } if multiplier.is_finite() && multiplier > 0.0 => {
            player.set_speed(multiplier)
        }
        Action::Speed { .. } => {
            return Err(BrpError::internal("Expected a positive finite multiplier"));
        }
    }
    if !matches!(action, Action::State) {
        redraw.write(RequestRedraw);
    }
    Ok(Some(State {
        frame: player.frame(),
        elapsed_seconds: player.elapsed,
        speed: player.speed,
        mode: match player.transport {
            Transport::Stopped => "stopped",
            Transport::Playing => "playing",
            Transport::Paused => "paused",
            Transport::Finished => "finished",
        },
    }))
}
