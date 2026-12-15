#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod action;
mod canvas;
mod canvas3d;
mod choice;
mod mount;
mod number;
#[cfg(feature = "brp")]
mod resources;
mod slider;
mod state;
mod text_input;

use bevy::prelude::*;

pub use mount::scene;
pub use slider::scene as slider_scene;

#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MountInteractive;

pub struct InteractiveRepliesPlugin;

impl Plugin for InteractiveRepliesPlugin {
    fn build(&self, app: &mut App) {
        action::install(app);
        canvas::install(app);
        canvas3d::install(app);
        state::install(app);
        choice::install(app);
        number::install(app);
        mount::install(app);
        #[cfg(feature = "brp")]
        resources::install(app);
        slider::install(app);
        text_input::install(app);
    }
}
