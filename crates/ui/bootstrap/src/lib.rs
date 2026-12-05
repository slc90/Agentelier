#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod application;
mod assistant_assets;
mod main_window_visibility;
mod system_tray;
mod window_startup;

pub use application::run;
mod workspace;
