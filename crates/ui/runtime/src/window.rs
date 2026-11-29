use bevy::window::{EnabledButtons, Window};
use bevy_widgetry::window::WidgetryWindowControlsConfig;

pub const FIXED_WINDOW_CONTROLS: WidgetryWindowControlsConfig = WidgetryWindowControlsConfig {
    resizable: false,
    minimize_visible: false,
    maximize_visible: false,
    close_visible: true,
};

pub fn fixed_window(mut window: Window) -> Window {
    window.resizable = FIXED_WINDOW_CONTROLS.resizable;
    window.enabled_buttons = EnabledButtons {
        minimize: false,
        maximize: false,
        close: true,
    };
    window
}
