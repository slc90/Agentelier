#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

#[cfg(feature = "brp")]
mod brp;
mod indicator;
mod projects;

use agentelier_ui_runtime as _;
use bevy::prelude::*;

pub use projects::section;

pub struct ProjectsPlugin;

impl Plugin for ProjectsPlugin {
    fn build(&self, app: &mut App) {
        projects::install(app);
        indicator::install(app);
        #[cfg(feature = "brp")]
        brp::install(app);
    }
}
