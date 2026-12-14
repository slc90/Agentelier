use super::{Cues, Motion};
use agentelier_ui_runtime::brp::{Request, register_method};
use agentelier_ui_workspace_art::PortraitPose;
use bevy::prelude::*;
use schemars::JsonSchema;
use serde::Serialize;

pub(super) fn install(app: &mut App) {
    register_method(
        app,
        "portrait_state",
        "Read the main window assistant's attention, visible pose, voice and last expression latency.",
        state,
    );
}

#[derive(Serialize, JsonSchema)]
struct State {
    action: String,
    age: f32,
    elapsed: f64,
    eyes: [f32; 2],
    gaze: [f32; 2],
    head: [f32; 2],
    tilt: f32,
    mouth: f32,
    hand: f32,
    pencil_tip: [f32; 2],
    blush: f32,
    star: f32,
    spot: Option<String>,
    pull: [f32; 2],
    warmth: f32,
    teasing: f32,
    lamp: f32,
    mouth_form: f32,
    brightness: Option<f32>,
    accent: Option<f32>,
    gesture: Option<String>,
    speech: Option<String>,
    emphasis: bool,
    waiting: bool,
    reaction: Option<String>,
    decision_ms: Option<u64>,
    send_ms: Option<u64>,
    headers_ms: Option<u64>,
    processing_ms: Option<u64>,
}

fn state(
    In(params): Request,
    motion: Res<Motion>,
    cues: Res<Cues>,
    pose: Res<PortraitPose>,
) -> Result<State, agentelier_ui_runtime::brp::BrpError> {
    params?;
    Ok(State {
        action: format!("{:?}", motion.action),
        age: motion.age,
        elapsed: motion.elapsed,
        eyes: [pose.left_eye, pose.right_eye],
        gaze: [pose.gaze_x, pose.gaze_y],
        head: [pose.head_x, pose.head_y],
        tilt: pose.tilt,
        mouth: pose.mouth,
        hand: pose.hand,
        pencil_tip: pose.pencil_tip().to_array(),
        blush: pose.blush,
        star: pose.light.y,
        spot: cues.touch.spot().map(|s| format!("{s:?}")),
        pull: pose.pull.zw().to_array(),
        warmth: cues.touch.warmth,
        teasing: cues.touch.teasing,
        lamp: pose.glow,
        mouth_form: pose.smile,
        brightness: cues.voice.map(|sample| sample.brightness),
        accent: cues.voice.map(|sample| sample.accent),
        gesture: cues.last.and_then(|s| s.gesture).map(|g| format!("{g:?}")),
        speech: cues.voice.map(|v| format!("{:?}", v.emotion)),
        emphasis: cues.voice.is_some_and(|v| v.emphasis),
        waiting: cues.watching.is_some(),
        reaction: cues.last.and_then(|s| s.emotion).map(|e| format!("{e:?}")),
        decision_ms: cues.last.map(|s| s.elapsed_ms),
        send_ms: cues.last.and_then(|s| s.send_ms),
        headers_ms: cues.last.and_then(|s| s.headers_ms),
        processing_ms: cues.last.and_then(|s| s.processing_ms),
    })
}
