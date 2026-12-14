#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod background;
pub mod flat_button;
mod hide_button;
mod main_window;
pub mod menu;
mod workspace;

use bevy::prelude::*;

pub use background::{SPLASH_MINT, WindowBackground};
pub use main_window::{main_window, primary_window};
pub use workspace::centered_title_item;

pub struct ShellPlugin;

impl Plugin for ShellPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(UiMaterialPlugin::<WindowBackground>::default());
        app.add_systems(Update, hide_button::fade);
        #[cfg(feature = "brp")]
        app.register_type::<workspace::SidebarToggle>();
        #[cfg(feature = "brp")]
        agentelier_ui_runtime::brp::track_named_entities(
            app,
            "main",
            &[
                ("MainHideButton", "window.close"),
                ("MainTitleBar", "window.title_bar"),
                ("Workspace", "workspace.root"),
                ("WorkspaceSidebar", "workspace.sidebar"),
                ("WorkspaceSidebarToggle", "workspace.sidebar_toggle"),
                ("WorkspaceContent", "workspace.content"),
            ],
        );
    }
}
