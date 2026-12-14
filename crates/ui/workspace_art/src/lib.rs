#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod background;
mod pose;

use bevy::prelude::*;

pub use background::{WorkspaceArt, surface};
pub use pose::PortraitPose;

pub struct WorkspaceArtPlugin;

impl Plugin for WorkspaceArtPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(UiMaterialPlugin::<background::WindowBackground>::default())
            .init_resource::<PortraitPose>();
    }
}
