#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod window;

use bevy::prelude::*;

#[derive(Event)]
pub struct OpenSkills;

pub struct SkillsWindowPlugin;

impl Plugin for SkillsWindowPlugin {
    fn build(&self, app: &mut App) {
        window::install(app);
    }
}
