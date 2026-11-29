#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod login_ui;

pub use login_ui::{LoginUiPlugin, login_avatar, login_entry};
