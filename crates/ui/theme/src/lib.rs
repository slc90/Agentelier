#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

use agentelier_ui_runtime as _;

mod palette;
mod wash;

pub use wash::{Wash, surface};

pub const REPLY_ARTIFACT_GAP: f32 = 8.0;
pub const REPLY_ARTIFACT_COLUMN_WIDTH: f32 = 240.0;

pub use palette::{
    CONTROL, DIALOG, DIVIDER, FOCUS, HOVER, MUTED, PRIMARY, SELECTED, SIDEBAR, TEXT, ThemePlugin,
    WORKSPACE, danger_text_colors, destructive_button_colors, main_window_colors,
    main_window_title_bar_gradients, secondary_button, secondary_button_color_overrides,
};
