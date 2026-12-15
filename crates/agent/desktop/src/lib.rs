#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod bitmap;
mod capture;
pub mod doodle;
mod input;
mod uia;
mod window;

pub use capture::{CaptureSource, ScreenCapture, capture_desktop, capture_region, display_bounds};
pub use input::{
    InputState, Key, MouseButton, double_click_interval, mouse_position, move_cursor, scroll,
};
pub use uia::{
    Automation, ControlAction, EventOptions, FindQuery, ListAction, QueryOptions, SnapshotOptions,
    SnapshotPageOptions, TableAction, Target, TextAction, TreeOptions, ValueAction, WaitOptions,
    WindowAction,
};
pub use window::{Bounds, WindowDetails, WindowIdentity, Windows};

pub struct DesktopError {
    pub code: &'static str,
    pub message: String,
}

impl DesktopError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

pub type DesktopResult<T> = Result<T, DesktopError>;
