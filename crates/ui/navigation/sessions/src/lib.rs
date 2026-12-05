#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod indicator;
mod sessions;

use agentelier_ui_runtime as _;
use bevy::prelude::*;

pub use indicator::project as project_indicator;
pub use sessions::recent;

pub struct SessionsPlugin;

#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SessionsPopulate;

impl Plugin for SessionsPlugin {
    fn build(&self, app: &mut App) {
        sessions::install(app);
    }
}
