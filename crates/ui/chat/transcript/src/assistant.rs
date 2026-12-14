use agentelier_bridge_connection::SessionId;
use agentelier_ui_assistant_animation::{AssistantAction as Motion, AssistantAssets};
use agentelier_ui_chat_activity::ChatActivity;
use agentelier_ui_chat_activity::{CompactionTarget, MotionTarget, Stage};
use agentelier_ui_sprite_animation::{SpriteAnimation, SpriteAnimationFinished, crossfade_layer};
use bevy::{prelude::*, ui::widget::NodeImageMode, window::RequestRedraw};
use std::time::Duration;

const MOTION_CROSSFADE: Duration = Duration::from_millis(100);
const ANIMATION_SIZE: f32 = 112.0;

#[derive(Component)]
pub(super) struct ReplyMotion {
    pub(super) stage: Stage,
    pub(super) target: MotionTarget,
    playing: Option<Motion>,
}

#[derive(Component)]
pub(super) struct MotionEffect;

pub(super) fn avatar(image: Handle<Image>, size: u32) -> impl Scene {
    let size = px(size as f32);
    bsn! {
        Name("ChatAssistantAvatar") Pickable::IGNORE
        Node { width: size, height: size, flex_shrink: 0.0, border_radius: BorderRadius::all(percent(50)) }
        ImageNode { image: {image.clone()}, image_mode: NodeImageMode::Stretch }
    }
}

fn motion(stage: Stage, target: MotionTarget) -> impl Scene {
    bsn! {
        Name("ChatAssistantActivity") Pickable::IGNORE
        template(|_| Ok(SpriteAnimation::default()))
        template(move |_| Ok(ReplyMotion { stage, target, playing: None }))
        Node { display: Display::None, width: px(ANIMATION_SIZE), height: px(ANIMATION_SIZE),
            flex_shrink: 0.0, margin: UiRect::new(px(0), px(0), px(4), px(0)) }
    }
}

fn layered_motion(stage: Stage, target: MotionTarget, effect_name: &'static str) -> impl Scene {
    bsn! {
        @motion(stage, target)
        Children [
            @effect(effect_name)--
            @crossfade_layer(MOTION_CROSSFADE)
        ]
    }
}

fn effect(name: &'static str) -> impl Scene {
    bsn! {
        Name(name) Pickable::IGNORE ZIndex(1)
        template(|_| Ok(MotionEffect))
        template(|_| Ok(SpriteAnimation::default()))
        Node {
            display: Display::None, position_type: PositionType::Absolute,
            left: px(0), top: px(0), width: percent(100), height: percent(100)
        }
    }
}

pub(super) fn reply_motion(stage: Stage, target: MotionTarget) -> impl Scene {
    layered_motion(stage, target, "ChatReconnectSignal")
}

pub(super) fn tool_motion(session: SessionId) -> impl Scene {
    motion(Stage::UsingTools, MotionTarget::Tool(session))
}

pub(super) fn compaction_motion(stage: Stage, target: CompactionTarget) -> impl Scene {
    layered_motion(
        stage,
        MotionTarget::Compaction(target),
        "ChatCompactionScatter",
    )
}

pub(super) fn install(app: &mut App) {
    app.add_systems(Update, sync.after(crate::transcript::show_progress))
        .add_observer(complete);
}

type Replies<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut ReplyMotion,
        &'static mut SpriteAnimation,
        &'static mut Node,
        Option<&'static Children>,
    ),
    Without<MotionEffect>,
>;
type Effects<'w, 's> =
    Query<'w, 's, (&'static mut SpriteAnimation, &'static mut Node), With<MotionEffect>>;

fn sync_effect(
    effects: &mut Effects,
    children: Option<&Children>,
    stage: Stage,
    assets: &AssistantAssets,
) {
    if stage == Stage::UsingTools {
        return;
    }
    let children = children.unwrap_or_else(|| panic!("Missing assistant animation layers"));
    let (mut effect, mut node) = effects
        .get_mut(children[0])
        .unwrap_or_else(|reason| panic!("Missing assistant animation effect player: {reason}"));
    let action = match stage {
        Stage::Reconnecting => Some(Motion::ReconnectSignal),
        Stage::CompactionFailure => Some(Motion::CompactionScatter),
        _ => None,
    };
    if let Some(action) = action {
        effect.play(assets.clip(action));
        node.display = Display::Flex;
    } else if node.display != Display::None {
        effect.stop();
        node.display = Display::None;
    }
}

fn sync(
    assets: Res<AssistantAssets>,
    mut replies: Replies,
    mut effects: Effects,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    if !assets.ready() {
        return;
    }
    for (mut reply, mut player, mut node, children) in &mut replies {
        let next = match (reply.stage, reply.playing) {
            (Stage::Hidden, Some(_)) => None,
            (Stage::Hidden, None)
            | (
                Stage::Thinking { .. },
                Some(Motion::EnterThinking | Motion::Thinking | Motion::ReturnThinking),
            )
            | (Stage::Speaking, Some(Motion::EnterSpeaking | Motion::Speaking))
            | (Stage::UsingTools, Some(Motion::UsingTools))
            | (Stage::Reconnecting, Some(Motion::Reconnecting))
            | (Stage::Settling, Some(Motion::Finish))
            | (Stage::Failure | Stage::CompactionFailure, Some(Motion::Failure))
            | (Stage::Compacting, Some(Motion::Compacting))
            | (Stage::CompactionSuccess, Some(Motion::CompactionSuccess)) => continue,
            (Stage::Thinking { returning: false }, _) => Some(Motion::EnterThinking),
            (Stage::Thinking { returning: true }, _) => Some(Motion::ReturnThinking),
            (Stage::Speaking, _) => Some(Motion::EnterSpeaking),
            (Stage::UsingTools, _) => Some(Motion::UsingTools),
            (Stage::Reconnecting, _) => Some(Motion::Reconnecting),
            (Stage::Settling, _) => Some(Motion::Finish),
            (Stage::Failure | Stage::CompactionFailure, _) => Some(Motion::Failure),
            (Stage::Compacting, _) => Some(Motion::Compacting),
            (Stage::CompactionSuccess, _) => Some(Motion::CompactionSuccess),
        };
        sync_effect(&mut effects, children, reply.stage, &assets);
        if let Some(action) = next {
            player.play(assets.clip(action));
            node.display = Display::Flex;
        } else {
            player.stop();
            node.display = Display::None;
        }
        reply.playing = next;
        redraw.write(RequestRedraw);
    }
}

fn complete(
    event: On<SpriteAnimationFinished>,
    assets: Res<AssistantAssets>,
    mut requests: ResMut<ChatActivity>,
    mut replies: Replies,
    mut effects: Effects,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    let Ok((mut reply, mut player, mut node, children)) = replies.get_mut(event.entity) else {
        return;
    };
    let next = match (reply.stage, reply.playing) {
        (Stage::Thinking { .. }, Some(Motion::EnterThinking | Motion::ReturnThinking)) => {
            Motion::Thinking
        }
        (Stage::Speaking, Some(Motion::EnterSpeaking)) => Motion::Speaking,
        (Stage::Settling, Some(Motion::Finish))
        | (Stage::Failure | Stage::CompactionFailure, Some(Motion::Failure))
        | (Stage::CompactionSuccess, Some(Motion::CompactionSuccess)) => {
            player.stop();
            node.display = Display::None;
            reply.stage = Stage::Hidden;
            reply.playing = None;
            sync_effect(&mut effects, children, Stage::Hidden, &assets);
            requests.finish_motion(reply.target);
            redraw.write(RequestRedraw);
            return;
        }
        _ => return,
    };
    player.play(assets.clip(next));
    reply.playing = Some(next);
    redraw.write(RequestRedraw);
}

#[cfg(feature = "brp")]
impl ReplyMotion {
    pub(super) fn action(&self) -> Option<&'static str> {
        self.playing.map(|kind| match kind {
            Motion::EnterThinking => "enter_thinking",
            Motion::Thinking => "thinking",
            Motion::EnterSpeaking => "enter_speaking",
            Motion::Speaking => "speaking",
            Motion::UsingTools => "using_tools",
            Motion::Reconnecting => "reconnecting",
            Motion::ReturnThinking => "return_thinking",
            Motion::Finish => "finish",
            Motion::Failure if self.stage == Stage::CompactionFailure => "compaction_failure",
            Motion::Failure => "failure",
            Motion::Compacting => "compacting",
            Motion::CompactionSuccess => "compaction_success",
            Motion::CompactionScatter | Motion::ReconnectSignal => {
                unreachable!("Assistant effects only play on the effect layer")
            }
        })
    }
}
