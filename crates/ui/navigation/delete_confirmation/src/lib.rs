#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod archive;
#[cfg(feature = "brp")]
mod brp;
mod dialog;

use bevy::prelude::*;

pub struct DeleteConfirmationPlugin;

impl Plugin for DeleteConfirmationPlugin {
    fn build(&self, app: &mut App) {
        dialog::install(app);
        archive::install(app);
        #[cfg(feature = "brp")]
        brp::install(app);
    }
}
