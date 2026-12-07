#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod window;

use bevy::prelude::*;
use bevy_widgetry::{collapsible::WidgetryCollapsiblePlugin, tabs::WidgetryTabsPlugin};

#[derive(Event)]
pub struct OpenMcp;

pub struct McpWindowPlugin;

impl Plugin for McpWindowPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<WidgetryCollapsiblePlugin>() {
            app.add_plugins(WidgetryCollapsiblePlugin);
        }
        if !app.is_plugin_added::<WidgetryTabsPlugin>() {
            app.add_plugins(WidgetryTabsPlugin);
        }
        window::install(app);
    }
}
