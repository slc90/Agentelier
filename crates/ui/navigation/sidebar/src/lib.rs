#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod groups;
mod stationery;
pub use stationery::new_chat;
mod row_menu;

use agentelier_ui_runtime as _;
use bevy::prelude::*;

pub use groups::{
    CollapsedGroups, Group, GroupContent, SIDEBAR_LEVEL_INDENT, group_button, row_colors, scene,
    section_button, sidebar_action, sidebar_icon, sidebar_row, unread_dot,
};
pub use row_menu::{Target, button as menu_button};

#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PopulateGroups;

pub struct SidebarPlugin;

impl Plugin for SidebarPlugin {
    fn build(&self, app: &mut App) {
        groups::install(app);
        stationery::install(app);
        row_menu::install(app);
        #[cfg(feature = "brp")]
        agentelier_ui_runtime::brp::track_named_entities(
            app,
            "chat",
            &[("ChatNavigation", "navigation")],
        );
    }
}
