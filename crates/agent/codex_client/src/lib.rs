#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod api;
mod chat;
mod client;
mod images;
mod models;
mod release;
mod service;
mod usage;
mod video;

pub use agentelier_agent_account::AccountBinding;
pub use api::ApiKey;
pub use chat::socket::ReplyTurn;
pub use chat::{
    Completion, ReplyError, ReplyOutput, ReplyProgress, RequestInput, RequestSource, RequestTools,
};
pub use client::CodexClient;
pub use release::codex_update_available;
pub use usage::{CodexUsage, CodexUsageWindow};
