#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod animation;
mod decode;
mod editor;
mod window;

pub use animation::{Animation, DecodedImage, render_image};
use bevy::prelude::*;
pub use decode::{decode, decode_static};
pub use editor::{can_open as can_edit, open as open_editor};
pub use window::{ImageEntry, preview_click};

#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ImagePlayback;

pub struct ChatImagesPlugin;

impl Plugin for ChatImagesPlugin {
    fn build(&self, app: &mut App) {
        window::install(app);
        editor::install(app);
        app.add_systems(Update, animation::advance.in_set(ImagePlayback));
    }
}
