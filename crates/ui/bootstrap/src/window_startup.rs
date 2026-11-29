use agentelier_ui_runtime::window::fixed_window;
#[cfg(feature = "brp")]
use bevy::ecs::system::NonSendMarker;
use bevy::prelude::*;
#[cfg(feature = "brp")]
use bevy::window::PrimaryWindow;
use bevy::window::{MonitorSelection, WindowPosition, WindowResolution};
#[cfg(feature = "brp")]
use bevy::winit::WINIT_WINDOWS;
use bevy_widgetry::window::prepare_native_window;
#[cfg(feature = "brp")]
use winit::window::WindowLevel;

#[cfg(feature = "brp")]
const BRP_WINDOW_FOCUSED: &str = "BRP_EXTRAS_WINDOW_FOCUSED";

#[cfg(feature = "brp")]
pub(crate) fn requested_background_start() -> bool {
    std::env::var_os(BRP_WINDOW_FOCUSED).is_some_and(|value| value == "false")
}

pub(crate) fn primary_window(start_in_background: bool) -> Window {
    prepare_native_window(fixed_window(Window {
        title: "agentelier".into(),
        resolution: WindowResolution::new(1920, 1080),
        position: WindowPosition::Centered(MonitorSelection::Primary),
        focused: !start_in_background,
        visible: !start_in_background,
        ..default()
    }))
}

#[cfg(feature = "brp")]
pub(crate) fn show_in_background(
    mut primary: Query<(Entity, &mut Window), With<PrimaryWindow>>,
    _main_thread: NonSendMarker,
) {
    let (entity, mut window) = primary
        .single_mut()
        .unwrap_or_else(|error| panic!("Cannot find the primary window at startup: {error}"));
    WINIT_WINDOWS.with_borrow(|windows| {
        let native_window = windows
            .get_window(entity)
            .unwrap_or_else(|| panic!("Missing native primary window at startup"));
        // Finish ordering the window before the first frame is rendered.
        // On Windows, resetting the level leaves a non-topmost window in place.
        native_window.set_visible(true);
        native_window.set_window_level(WindowLevel::AlwaysOnBottom);
        native_window.set_window_level(WindowLevel::Normal);
    });
    window.visible = true;
}
