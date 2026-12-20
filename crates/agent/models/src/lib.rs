#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

pub mod file_input;
mod model;
mod response;

pub use model::{
    ChatChannel, GPT_6_3_ASTRA, Model, ModelCapacity, ModelEdit, ModelSelection, PersistentBudget,
    PersistentSettings, ResponseUsage, SubagentSelection,
};
pub use response::{
    AssistantMessage, AssistantPhase, PrefixAddition, PrefixLayout, ReplaySettings,
};
