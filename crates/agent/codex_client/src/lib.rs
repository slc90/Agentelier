#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod api;
mod chat;
mod client;
mod images;
mod models;
mod service;
mod usage;

pub use agentelier_agent_account::AccountBinding;
pub use api::{ApiConfig, ApiConfigSnapshot, ApiKey};
pub use chat::{Completion, ReplyOutput, ReplyProgress, RequestInput, RequestSource};
pub use client::CodexClient;
pub use usage::{CodexUsage, CodexUsageWindow};
