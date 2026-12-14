#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod background;
mod portrait;
mod pose;

use bevy::{asset::AssetPath, prelude::*};

pub use background::{WorkspaceArt, surface};
pub use portrait::PortraitTarget;
pub use pose::PortraitPose;

pub struct WorkspaceArtPlugin(pub AssetPath<'static>);

impl Plugin for WorkspaceArtPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(UiMaterialPlugin::<background::WindowBackground>::default())
            .init_resource::<PortraitPose>();
        portrait::install(app, self.0.clone());
        #[cfg(feature = "brp")]
        agentelier_ui_runtime::brp::track_named_entities(
            app,
            "main",
            &[
                ("WatercolorAssistant", "window.background"),
                ("WatercolorCamera", "window.background.camera"),
            ],
        );
    }
}
