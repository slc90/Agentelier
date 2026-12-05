#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod groups;
mod row_menu;

use agentelier_ui_runtime as _;
use bevy::prelude::*;

pub use groups::{
    CollapsedGroups, Group, GroupContent, SIDEBAR_LEVEL_INDENT, group_button, row_colors, scene,
    section_button, sidebar_action, sidebar_icon, sidebar_row,
};
pub use row_menu::{Target, button as menu_button};

pub struct SidebarPlugin;

impl Plugin for SidebarPlugin {
    fn build(&self, app: &mut App) {
        groups::install(app);
        row_menu::install(app);
    }
}
