#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod agent_host;
mod config;
pub mod diagnostics;
pub mod window;

pub use agent_host::{AgentHost, AgentHostPlugin, AgentHostSystems, AgentMessage};
pub use config::{
    ALLOWED_SCALE_FACTORS, AppConfig, ConfigFile, ConfirmLoginDirectoryError,
    ConfirmedLoginDirectory, LoadedConfig, load_config,
};
