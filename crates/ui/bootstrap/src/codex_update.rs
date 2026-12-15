use agentelier_bridge_connection::ConnectionEvent;
use agentelier_ui_agent_host::AgentMessage;
use agentelier_ui_assets as assets;
use bevy::{prelude::*, ui::Val2, window::PrimaryWindow};
use bevy_widgetry::icon::{
    WidgetryIcon, WidgetryIconColorOverrides, WidgetryIconStateColorOverrides,
};

const ICON_SIZE: u32 = 32;
const CYCLE: f32 = 2.6;
const JUMP: f32 = 0.54;
const REBOUND: f32 = 0.32;
const HEIGHT: f32 = 6.0;
const TILT: f32 = 0.18;
const LANDING_SECONDS: f32 = 0.075;
const REBOUND_HEIGHT_RATIO: f32 = 0.36;
const REBOUND_TILT_RATIO: f32 = 0.6;
const REST_OFFSET: f32 = 2.0;
const REST_ALPHA: f32 = 0.32;
const GLOW_GAIN: f32 = 0.55;
const SQUASH: Vec2 = Vec2::new(0.10, -0.12);
const STRETCH: f32 = 0.04;
const GLOW: Color = Color::srgb_u8(255, 182, 67);

#[derive(Component, FromTemplate)]
pub(super) struct Indicator {
    bulb: Entity,
    elapsed: f32,
}

pub(super) fn scene() -> impl Scene {
    bsn! {
        Name("CodexUpdateIndicator")
        @agentelier_ui_shell::centered_title_item(-crate::TITLE_ORNAMENT_OFFSET)
        Indicator { bulb: #Bulb, elapsed: 0.0 }
        template(|_| Ok(AccessibleLabel::new("Codex CLI 有更新")))
        Node { display: Display::None, width: px(ICON_SIZE as f32), height: px(ICON_SIZE as f32) }
        Children [
            #Bulb Name("CodexUpdateBulb") Pickable::IGNORE
            Node {
                width: px(14), height: px(14), border_radius: BorderRadius::MAX,
                align_items: AlignItems::Center, justify_content: JustifyContent::Center,
            }
            template(|_| Ok(BoxShadow::new(GLOW, px(0), px(-2), px(2), px(10))))
            Children [
                @WidgetryIcon {
                    @path: assets::codex_update_icon(),
                    @max_size: {Some(UVec2::splat(ICON_SIZE))},
                    @colors: {WidgetryIconColorOverrides {
                        normal: WidgetryIconStateColorOverrides {foreground: Some(Color::WHITE)},
                        ..default()
                    }},
                }
                Node { flex_shrink: 0.0 }
                Pickable::IGNORE
            ]
        ]
    }
}

pub(super) fn animate(
    mut messages: MessageReader<AgentMessage>,
    mut indicators: Query<(&mut Indicator, &mut Node)>,
    mut bulbs: Query<(&mut UiTransform, &mut BoxShadow)>,
    window: Single<&Window, With<PrimaryWindow>>,
    time: Res<Time>,
) {
    let available = messages
        .read()
        .any(|message| matches!(message.0, ConnectionEvent::CodexUpdateAvailable));
    for (mut indicator, mut node) in &mut indicators {
        if available {
            node.display = Display::Flex;
        }
        if node.display == Display::None || !window.visible {
            continue;
        }
        let previous = indicator.elapsed;
        indicator.elapsed = (previous + time.delta_secs()) % CYCLE;
        let t = indicator.elapsed;
        if previous >= JUMP + REBOUND && t >= JUMP + REBOUND {
            continue;
        }
        let (mut transform, mut glow) = bulbs
            .get_mut(indicator.bulb)
            .unwrap_or_else(|error| panic!("Missing Codex update bulb: {error}"));
        let arc = |phase: f32| {
            let p = phase.clamp(0.0, 1.0);
            4.0 * p * (1.0 - p)
        };
        let jump = arc(t / JUMP);
        let rebound = arc((t - JUMP) / REBOUND);
        let lift = jump + REBOUND_HEIGHT_RATIO * rebound;
        let squash = (1.0 - (t - JUMP).abs() / LANDING_SECONDS).max(0.0);
        transform.translation = Val2::px(0.0, REST_OFFSET - HEIGHT * lift);
        transform.rotation = Rot2::radians(TILT * (jump - REBOUND_TILT_RATIO * rebound));
        transform.scale = Vec2::ONE + SQUASH * squash + Vec2::Y * STRETCH * lift;
        glow.0[0].color = GLOW.with_alpha(REST_ALPHA + GLOW_GAIN * lift);
    }
}
