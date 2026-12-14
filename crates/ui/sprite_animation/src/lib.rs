#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod player;

pub use player::{
    AnimationNodes, Playback, SpriteAnimation, SpriteAnimationFinished, SpriteAnimationPlugin,
    SpriteClip, animation_visible, crossfade_layer,
};
