#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

use agentelier_ui_runtime as _;

mod ribbon;

pub use ribbon::{Bookmark, BookmarkPlugin};
