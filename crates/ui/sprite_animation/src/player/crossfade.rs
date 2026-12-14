use super::{AnimationNodes, SpriteAnimation, SpriteClip, Transport, animation_visible};
use bevy::{prelude::*, time::Real};
use std::time::Duration;

#[derive(Component)]
#[require(ImageNode)]
pub(super) struct Crossfade {
    duration: f64,
    original_tint: Option<Color>,
}

pub fn crossfade_layer(duration: Duration) -> impl Scene {
    assert!(
        !duration.is_zero(),
        "Sprite crossfade needs a positive duration"
    );
    bsn! {
        Name("SpriteCrossfade") Pickable::IGNORE
        template(move |_| Ok(Crossfade {
            duration: duration.as_secs_f64(),
            original_tint: None,
        }))
        Node {
            position_type: PositionType::Absolute,
            left: px(0), top: px(0), width: percent(100), height: percent(100)
        }
    }
}

fn starts_with(clip: &SpriteClip, image: &ImageNode) -> bool {
    image.image == clip.image
        && image
            .texture_atlas
            .as_ref()
            .is_some_and(|atlas| atlas.layout == clip.layout && atlas.index == clip.frames[0].1)
}

impl Crossfade {
    fn clear(&mut self, current: &mut ImageNode, previous: &mut ImageNode) {
        if let Some(tint) = self.original_tint.take() {
            current.color = tint;
            *previous = ImageNode::default();
        }
    }
}

pub(super) fn update(
    time: Res<Time<Real>>,
    nodes: AnimationNodes,
    mut layers: Query<(&ChildOf, &mut Crossfade, &mut ImageNode)>,
    mut players: Query<(&SpriteAnimation, &mut ImageNode), Without<Crossfade>>,
) {
    for (parent, mut fade, mut previous) in &mut layers {
        let (player, mut current) = players
            .get_mut(parent.parent())
            .unwrap_or_else(|reason| panic!("Missing sprite crossfade player: {reason}"));
        let starting = player.frame.is_none() && player.was_visible;
        if !starting && fade.original_tint.is_none() {
            continue;
        }
        let Some(clip) = &player.clip else {
            fade.clear(&mut current, &mut previous);
            continue;
        };
        let halfway = clip.duration * 0.5;
        let progress = player.elapsed_at_update(&time) / fade.duration.min(halfway);
        if progress >= 1.0
            || (!player.was_visible && player.frame.is_none())
            || !animation_visible(parent.parent(), &nodes)
        {
            fade.clear(&mut current, &mut previous);
            continue;
        }
        if starting && fade.original_tint.is_none() && starts_with(clip, &current) {
            continue;
        }
        let tint = *fade.original_tint.get_or_insert(current.color);
        if starting {
            // A second interruption can arrive while the incoming sprite is still transparent.
            // Retain the dominant pose instead of stacking another layer or flashing that sprite.
            if previous.texture_atlas.is_none() || previous.color.alpha() <= tint.alpha() * 0.5 {
                *previous = current.clone();
            }
            if starts_with(clip, &previous) {
                fade.clear(&mut current, &mut previous);
                continue;
            }
        } else if player.transport == Transport::Paused {
            continue;
        }
        let t = progress as f32;
        // Standard source-over blending darkens the overlap when both layers are half opaque.
        // Bring the lower layer up earlier to keep the shared silhouette solid.
        current.color = tint.with_alpha(tint.alpha() * (1.0 - (1.0 - t).powi(4)));
        previous.color = tint.with_alpha(tint.alpha() * (1.0 - t * t * (3.0 - 2.0 * t)));
    }
}
