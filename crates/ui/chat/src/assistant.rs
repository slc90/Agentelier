use agentelier_bridge_connection::{MessageId, SessionId, TurnId};
use agentelier_ui_shell::sprite_animation::{SpriteAnimation, SpriteAnimationFinished, SpriteClip};
use bevy::{prelude::*, ui::widget::NodeImageMode, window::RequestRedraw};
use std::{collections::HashMap, sync::Arc};

const AVATAR_SIZE: f32 = 32.0;
const ANIMATION_SIZE: f32 = 64.0;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReplyAction {
    EnterThinking,
    Thinking,
    EnterSpeaking,
    Speaking,
    ReturnThinking,
    Finish,
    Failure,
    Compacting,
    CompactionSuccess,
    CompactionScatter,
}

use ReplyAction as Motion;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Stage {
    #[default]
    Hidden,
    Thinking {
        returning: bool,
    },
    Speaking,
    Settling,
    Failure,
    Compacting,
    CompactionSuccess,
    CompactionFailure,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct ReplyTarget {
    pub(super) session: SessionId,
    pub(super) response: MessageId,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct CompactionTarget {
    pub(super) session: SessionId,
    pub(super) turn: TurnId,
    pub(super) id: MessageId,
}

#[derive(Clone, Copy)]
pub(super) enum MotionTarget {
    Reply(ReplyTarget),
    Compaction(CompactionTarget),
}

#[derive(Component)]
pub(super) struct ReplyMotion {
    pub(super) stage: Stage,
    pub(super) target: MotionTarget,
    playing: Option<Motion>,
}

#[derive(Component)]
pub(super) struct CompactionScatter;

#[derive(SceneComponent, Clone, Default)]
#[scene(AvatarProps)]
struct AgentelierAvatar;

#[derive(Clone, Default)]
struct AvatarProps {
    image: Handle<Image>,
}

impl AgentelierAvatar {
    fn scene(props: AvatarProps) -> impl Scene {
        bsn! {
            Name("ChatAssistantAvatar") Pickable::IGNORE
            Node { width: px(AVATAR_SIZE), height: px(AVATAR_SIZE), flex_shrink: 0.0,
                border_radius: BorderRadius::all(percent(50)) }
            template(move |_| Ok(ImageNode { image: props.image.clone(), image_mode: NodeImageMode::Stretch, ..default() }))
        }
    }
}

#[derive(Resource, Default)]
pub struct ReplyAssets {
    pub avatar: Handle<Image>,
    pub clips: HashMap<ReplyAction, Arc<SpriteClip>>,
}

pub(super) fn avatar(image: Handle<Image>) -> impl Scene {
    bsn! { @AgentelierAvatar { @image: image } }
}

pub(super) fn motion(stage: Stage, target: MotionTarget) -> impl Scene {
    bsn! {
        Name("ChatAssistantActivity") Pickable::IGNORE
        template(|_| Ok(SpriteAnimation::default()))
        template(move |_| Ok(ReplyMotion { stage, target, playing: None }))
        Node { display: Display::None, width: px(ANIMATION_SIZE), height: px(ANIMATION_SIZE),
            flex_shrink: 0.0, margin: UiRect::new(px(0), px(0), px(4), px(0)) }
    }
}

pub(super) fn compaction_motion(stage: Stage, target: CompactionTarget) -> impl Scene {
    bsn! {
        @motion(stage, MotionTarget::Compaction(target))
        Children [
            Name("ChatCompactionScatter")
            Pickable::IGNORE
            template(|_| Ok(CompactionScatter))
            template(|_| Ok(SpriteAnimation::default()))
            Node {
                display: Display::None, position_type: PositionType::Absolute,
                left: px(0), top: px(0), width: percent(100), height: percent(100)
            }
        ]
    }
}

pub(super) fn install(app: &mut App) {
    app.init_resource::<ReplyAssets>()
        .add_systems(Update, sync.after(crate::transcript::show_progress))
        .add_observer(complete);
    #[cfg(feature = "brp")]
    crate::brp::install_reply_motion(app);
}

fn sync(
    assets: Res<ReplyAssets>,
    mut replies: Query<
        (
            &mut ReplyMotion,
            &mut SpriteAnimation,
            &mut Node,
            Option<&Children>,
        ),
        Without<CompactionScatter>,
    >,
    mut scatter: Query<(&mut SpriteAnimation, &mut Node), With<CompactionScatter>>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    if assets.clips.is_empty() {
        return;
    }
    for (mut reply, mut player, mut node, children) in &mut replies {
        let next = match (reply.stage, reply.playing) {
            (Stage::Hidden, Some(_)) => {
                player.stop();
                reply.playing = None;
                node.display = Display::None;
                redraw.write(RequestRedraw);
                continue;
            }
            (Stage::Hidden, None)
            | (
                Stage::Thinking { .. },
                Some(Motion::EnterThinking | Motion::Thinking | Motion::ReturnThinking),
            )
            | (Stage::Speaking, Some(Motion::EnterSpeaking | Motion::Speaking))
            | (Stage::Settling, Some(Motion::Finish))
            | (Stage::Failure | Stage::CompactionFailure, Some(Motion::Failure))
            | (Stage::Compacting, Some(Motion::Compacting))
            | (Stage::CompactionSuccess, Some(Motion::CompactionSuccess)) => continue,
            (Stage::Thinking { returning: false }, _) => Motion::EnterThinking,
            (Stage::Thinking { returning: true }, _) => Motion::ReturnThinking,
            (Stage::Speaking, _) => Motion::EnterSpeaking,
            (Stage::Settling, _) => Motion::Finish,
            (Stage::Failure | Stage::CompactionFailure, _) => Motion::Failure,
            (Stage::Compacting, _) => Motion::Compacting,
            (Stage::CompactionSuccess, _) => Motion::CompactionSuccess,
        };
        if reply.stage == Stage::CompactionFailure {
            let layer = children
                .and_then(|children| children.first())
                .unwrap_or_else(|| panic!("Compaction animation is missing its scatter layer"));
            let (mut effects, mut effects_node) = scatter
                .get_mut(*layer)
                .unwrap_or_else(|reason| panic!("Missing compaction scatter player: {reason}"));
            effects.play(Arc::clone(&assets.clips[&Motion::CompactionScatter]));
            effects_node.display = Display::Flex;
        }
        player.play(Arc::clone(&assets.clips[&next]));
        reply.playing = Some(next);
        node.display = Display::Flex;
        redraw.write(RequestRedraw);
    }
}

fn complete(
    event: On<SpriteAnimationFinished>,
    assets: Res<ReplyAssets>,
    mut requests: ResMut<crate::replies::Requests>,
    mut replies: Query<(&mut ReplyMotion, &mut SpriteAnimation, &mut Node)>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    let Ok((mut reply, mut player, mut node)) = replies.get_mut(event.entity) else {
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
            requests.finish_motion(reply.target);
            redraw.write(RequestRedraw);
            return;
        }
        _ => return,
    };
    player.play(Arc::clone(&assets.clips[&next]));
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
            Motion::ReturnThinking => "return_thinking",
            Motion::Finish => "finish",
            Motion::Failure if self.stage == Stage::CompactionFailure => "compaction_failure",
            Motion::Failure => "failure",
            Motion::Compacting => "compacting",
            Motion::CompactionSuccess => "compaction_success",
            Motion::CompactionScatter => unreachable!("Scatter only plays on the effect layer"),
        })
    }
}
