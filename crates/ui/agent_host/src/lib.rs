#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod agent_host;
pub mod archive;
#[cfg(feature = "brp")]
pub mod brp;
mod model_defaults;

pub use agent_host::{
    AgentHost, AgentHostPlugin, AgentHostSystems, AgentMessage, AppShutdownRequested,
    ModelDirectory,
};
pub use agentelier_bridge_connection::{Model, ModelEdit, ModelSelection};
pub use model_defaults::ModelDefaults;
