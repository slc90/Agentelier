#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

// Reuse Bevy and Widgetry dependencies linked by the UI runtime DLL.
use agentelier_ui_runtime as _;

mod activity;
mod motion;

pub use activity::{ChatActivity, ChatActivityPlugin, CompactionActivity, Unread};
pub use motion::{CompactionTarget, MotionTarget, ReplyTarget, Stage};
