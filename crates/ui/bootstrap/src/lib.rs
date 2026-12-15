#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

#[cfg(feature = "dev")]
use agentelier_ui_dev_host as _;

mod application;
mod background;
mod codex_update;
mod logging;
mod renderer;
mod splash;
#[cfg(feature = "brp")]
mod window_placement;

pub use application::run;
mod workspace;

const TITLE_ORNAMENT_OFFSET: f32 = 32.;
