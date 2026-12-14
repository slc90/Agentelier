#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod conversation;
mod skills;
mod tools;

pub use conversation::{
    ChatEvent, ContextPhase, ContextStatus, Conversation, EnqueueError, ReplyUpdate,
    RequestCompaction, SessionManager, SessionTarget, StopRequest,
};
pub use skills::{QueuedUser, SelectedMcpServer, SelectedSkill, SkillSuggestion};
pub use tools::{
    McpOperation, McpToolTarget, SpeechOpening, ToolDeclarations, ToolDestination, ToolDispatcher,
    ToolInvocation, TurnDestination,
};
