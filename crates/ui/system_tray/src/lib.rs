#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod tray;
mod visibility;

use bevy::prelude::*;

pub struct SystemTrayPlugin {
    tray_icon: &'static [u8],
    power_off_icon: &'static [u8],
}

impl SystemTrayPlugin {
    pub fn new(tray_icon: &'static [u8], power_off_icon: &'static [u8]) -> Self {
        Self {
            tray_icon,
            power_off_icon,
        }
    }
}

impl Plugin for SystemTrayPlugin {
    fn build(&self, app: &mut App) {
        tray::install(app, self.tray_icon, self.power_off_icon);
        visibility::install(app);
    }
}
