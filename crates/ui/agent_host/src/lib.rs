#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod agent_host;
pub mod archive;
#[cfg(feature = "brp")]
pub mod brp;
mod config;
mod model_defaults;

pub use agent_host::{
    AgentHost, AgentHostPlugin, AgentHostSystems, AgentMessage, AppShutdownRequested,
    ModelDirectory,
};
pub use agentelier_bridge_connection::{Model, ModelEdit, ModelSelection};
pub use config::{
    ALLOWED_SCALE_FACTORS, AppConfig, AvatarFile, AvatarFormat, AvatarSettings, ConfigFile,
    ConfirmLoginDirectoryError, ConfirmedLoginDirectory, LoadedConfig, load_config,
};
pub use model_defaults::ModelDefaults;
