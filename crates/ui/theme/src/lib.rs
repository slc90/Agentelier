#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

use agentelier_ui_runtime as _;

mod palette;

pub use palette::{
    DIVIDER, FOCUS, SIDEBAR, ThemePlugin, WORKSPACE, delete_text_colors, destructive_button_colors,
    main_window_colors, secondary_button, secondary_button_color_overrides,
};
