#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod archive;
mod window;

use bevy::prelude::*;

#[derive(Event)]
pub struct OpenSettings;

pub struct SettingsPlugin;

impl Plugin for SettingsPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(agentelier_ui_model_controls::ModelControlsPlugin);
        window::install(app);
        archive::install(app);
    }
}
