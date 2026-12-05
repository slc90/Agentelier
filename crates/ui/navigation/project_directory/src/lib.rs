#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

#[cfg(feature = "brp")]
mod brp;
mod dialog;

use bevy::prelude::*;

pub struct ProjectDirectoryPlugin;

impl Plugin for ProjectDirectoryPlugin {
    fn build(&self, app: &mut App) {
        dialog::install(app);
        #[cfg(feature = "brp")]
        brp::install(app);
    }
}
