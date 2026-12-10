use agentelier_ui_runtime::window::fixed_window;
use bevy::prelude::*;
use bevy::window::{MonitorSelection, WindowPosition, WindowResolution};
use bevy_widgetry::window::prepare_native_window;

#[cfg(feature = "brp")]
const BRP_WINDOW_FOCUSED: &str = "BRP_EXTRAS_WINDOW_FOCUSED";

#[cfg(feature = "brp")]
pub(crate) fn requested_background_start() -> bool {
    std::env::var_os(BRP_WINDOW_FOCUSED).is_some_and(|value| value == "false")
}

pub(crate) fn primary_window() -> Window {
    prepare_native_window(fixed_window(Window {
        title: "agentelier".into(),
        resolution: WindowResolution::new(1920, 1080),
        position: WindowPosition::Centered(MonitorSelection::Primary),
        focused: false,
        visible: false,
        ..default()
    }))
}
