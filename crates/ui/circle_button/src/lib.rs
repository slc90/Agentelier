#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

use agentelier_ui_runtime as _;

mod button;

pub use button::{CircleButtonPlugin, circle_button, circle_icon_button};
