#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod application;
mod codex_update;
mod logging;
mod renderer;
mod splash;
#[cfg(feature = "brp")]
mod window_startup;

pub use application::run;
mod workspace;
