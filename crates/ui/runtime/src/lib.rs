#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod agent_host;
#[cfg(feature = "brp")]
pub mod brp;
mod config;
pub mod diagnostics;
pub mod window;

pub use agent_host::{
    AgentHost, AgentHostPlugin, AgentHostSystems, AgentMessage, AppShutdownRequested,
    ModelDirectory,
};
pub use config::{
    ALLOWED_SCALE_FACTORS, AppConfig, AvatarFile, AvatarFormat, AvatarSettings, ConfigFile,
    ConfirmLoginDirectoryError, ConfirmedLoginDirectory, LoadedConfig, load_config,
};
