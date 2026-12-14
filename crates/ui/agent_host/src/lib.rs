#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod agent_host;
#[cfg(feature = "brp")]
pub mod brp;
mod codex_usage;
mod model_defaults;
mod voice_error;
mod world;
pub use world::{InteractiveArtifactRoot, MountedReplyArtifact, MountedSlider, ReplyArtifactView};

pub use agent_host::{
    AgentHost, AgentHostPlugin, AgentHostSystems, AgentMessage, AppShutdownRequested,
    ImageEditQueued, MicrophoneStatus, ModelDirectory, SpeakerEnrollment,
};
pub use agentelier_bridge_connection::{
    ChatChannel, Microphone, MicrophoneEvent, MicrophoneMode, Model, ModelEdit, ModelSelection,
    SubagentSelection,
};
pub use codex_usage::CodexUsageCache;
pub use model_defaults::ModelDefaults;
