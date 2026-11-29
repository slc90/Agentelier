#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod application;
mod assets;
mod background;
mod circle_button;
mod settings;
mod theme;
mod window_startup;
mod workspace;

pub use application::run;
