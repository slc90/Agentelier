#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod assistant;
mod background;
mod circle_button;
pub mod flat_button;
mod main_window;
pub mod sprite_animation;
mod theme;
mod workspace;

use background::WindowBackground;
use bevy::{asset::AssetPath, prelude::*};

pub use assistant::{AssistantAction, AssistantAssets};
pub use main_window::main_window;
pub use theme::{delete_text_colors, destructive_button_colors, secondary_button};

pub struct ShellPlugin;

impl Plugin for ShellPlugin {
    fn build(&self, app: &mut App) {
        theme::install(app);
        app.add_plugins(UiMaterialPlugin::<WindowBackground>::default());
        circle_button::install(app);
        #[cfg(feature = "brp")]
        agentelier_ui_runtime::brp::track_named_entities(
            app,
            "main",
            &[
                ("Workspace", "workspace.root"),
                ("WorkspaceSidebar", "workspace.sidebar"),
                ("WorkspaceContent", "workspace.content"),
            ],
        );
    }
}

pub fn circle_icon_button(path: AssetPath<'static>, size: u32) -> impl Scene {
    circle_button::button(bsn_list! { @circle_button::icon(path, size) })
}

pub use circle_button::button as circle_button;
