use bevy::{prelude::*, time::Real, ui::UiSystems, window::RequestRedraw};
use std::{sync::Arc, time::Duration};

#[cfg(feature = "brp")]
mod brp;
mod crossfade;

pub use crossfade::crossfade_layer;

pub struct SpriteAnimationPlugin;

impl Plugin for SpriteAnimationPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            PostUpdate,
            (crossfade::update, advance)
                .chain()
                .before(UiSystems::Content),
        );
        #[cfg(feature = "brp")]
        brp::install(app);
    }
}

#[derive(Clone, Copy)]
pub enum Playback {
    Once,
    Loop,
}

pub struct SpriteClip {
    image: Handle<Image>,
    layout: Handle<TextureAtlasLayout>,
    frames: Vec<(f64, usize)>,
    duration: f64,
    playback: Playback,
}

impl SpriteClip {
    pub fn new(
        image: Handle<Image>,
        layout: Handle<TextureAtlasLayout>,
        sequence: impl IntoIterator<Item = (usize, Duration)>,
        playback: Playback,
    ) -> Self {
        let mut duration = 0.0;
        let frames: Vec<_> = sequence
            .into_iter()
            .map(|(index, hold)| {
                assert!(!hold.is_zero(), "Atlas frame {index} has a zero duration");
                duration += hold.as_secs_f64();
                (duration, index)
            })
            .collect();
        assert!(
            !frames.is_empty(),
            "Sprite animation needs at least one frame"
        );
        Self {
            image,
            layout,
            frames,
            duration,
            playback,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Transport {
    #[default]
    Stopped,
    Playing,
    Paused,
    Finished,
}

#[derive(Component)]
#[require(ImageNode)]
pub struct SpriteAnimation {
    clip: Option<Arc<SpriteClip>>,
    elapsed: f64,
    speed: f32,
    transport: Transport,
    frame: Option<usize>,
    was_visible: bool,
}

impl Default for SpriteAnimation {
    fn default() -> Self {
        Self {
            clip: None,
            elapsed: 0.0,
            speed: 1.0,
            transport: Transport::Stopped,
            frame: None,
            was_visible: false,
        }
    }
}

impl SpriteAnimation {
    pub fn play(&mut self, clip: Arc<SpriteClip>) {
        self.clip = Some(clip);
        self.elapsed = 0.0;
        self.frame = None;
        self.transport = Transport::Playing;
    }

    pub fn set_paused(&mut self, paused: bool) {
        match (self.transport, paused) {
            (Transport::Playing, true) => self.transport = Transport::Paused,
            (Transport::Paused, false) => {
                self.transport = Transport::Playing;
                self.was_visible = false;
            }
            _ => {}
        }
    }

    pub fn stop(&mut self) {
        self.clip = None;
        self.elapsed = 0.0;
        self.transport = Transport::Stopped;
        self.frame = None;
        self.was_visible = false;
    }

    pub fn set_speed(&mut self, speed: f32) {
        assert!(
            speed.is_finite() && speed > 0.0,
            "Invalid sprite playback speed {speed}"
        );
        self.speed = speed;
    }

    pub fn frame(&self) -> Option<usize> {
        self.frame
    }

    fn elapsed_at_update(&self, time: &Time<Real>) -> f64 {
        if self.transport == Transport::Playing && self.frame.is_some() && self.was_visible {
            self.elapsed + time.delta_secs_f64() * f64::from(self.speed)
        } else {
            self.elapsed
        }
    }
}

#[derive(EntityEvent)]
pub struct SpriteAnimationFinished {
    pub entity: Entity,
}

pub type AnimationNodes<'w, 's> = Query<
    'w,
    's,
    (
        &'static Node,
        Option<&'static ChildOf>,
        Option<&'static Visibility>,
    ),
>;

pub fn animation_visible(mut entity: Entity, nodes: &AnimationNodes) -> bool {
    while let Ok((node, parent, visibility)) = nodes.get(entity) {
        if node.display == Display::None || visibility == Some(&Visibility::Hidden) {
            return false;
        }
        let Some(parent) = parent else { break };
        entity = parent.parent();
    }
    true
}

fn advance(
    time: Res<Time<Real>>,
    nodes: AnimationNodes,
    mut players: Query<(Entity, &mut SpriteAnimation, &mut ImageNode)>,
    mut commands: Commands,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    let mut needs_redraw = false;
    for (entity, mut player, mut display) in &mut players {
        if player.transport == Transport::Stopped {
            if display.texture_atlas.is_some() {
                display.texture_atlas = None;
                display.image = ImageNode::default().image;
                needs_redraw = true;
            }
            continue;
        }
        if !animation_visible(entity, &nodes) {
            if player.was_visible {
                player.was_visible = false;
            }
            continue;
        }
        if player.frame.is_some()
            && matches!(player.transport, Transport::Paused | Transport::Finished)
        {
            continue;
        }
        let player = &mut *player;
        let Some(clip) = &player.clip else { continue };
        player.elapsed = player.elapsed_at_update(&time);
        player.was_visible = true;

        if player.elapsed >= clip.duration && player.transport == Transport::Playing {
            match clip.playback {
                Playback::Loop => player.elapsed %= clip.duration,
                Playback::Once => {
                    player.transport = Transport::Finished;
                    commands.trigger(SpriteAnimationFinished { entity });
                }
            }
        }
        let position = clip
            .frames
            .partition_point(|(end, _)| *end <= player.elapsed);
        let frame = clip.frames[position.min(clip.frames.len() - 1)].1;
        if player.frame != Some(frame) {
            display.image = clip.image.clone();
            display.texture_atlas = Some(TextureAtlas {
                layout: clip.layout.clone(),
                index: frame,
            });
            player.frame = Some(frame);
            needs_redraw = true;
        }
        needs_redraw |= player.transport == Transport::Playing;
    }
    if needs_redraw {
        redraw.write(RequestRedraw);
    }
}
