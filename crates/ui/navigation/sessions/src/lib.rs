#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod indicator;
mod sessions;
mod title;

use agentelier_ui_runtime as _;
use bevy::prelude::*;

pub use sessions::recent;

pub struct SessionsPlugin;

impl Plugin for SessionsPlugin {
    fn build(&self, app: &mut App) {
        sessions::install(app);
        title::install(app);
    }
}
