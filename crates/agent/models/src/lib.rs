#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

#[cfg(feature = "dev")]
use agentelier_dev_dependencies as _;

mod model;
mod response;

pub use model::{
    ChatChannel, Model, ModelCapacity, ModelEdit, ModelSelection, ResponseUsage, SubagentSelection,
};
pub use response::{AssistantMessage, AssistantPhase};
