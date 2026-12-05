#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod connection;

use agentelier_agent_codex_oauth::CredentialStore;
use std::path::Path;

pub use agentelier_agent_runtime::projects::{Project, ProjectId, ProjectStore};
pub use agentelier_agent_runtime::sessions::{
    HistoryMessage, MessageId, NameSource, Reply, ReplyStatus, ResponseResult, SendRestriction,
    Session, SessionId, SessionStore, SessionSummary, Turn, TurnId, UserMessage,
};
pub use connection::Connection;

pub use agentelier_agent_codex_oauth::CredentialDirectoryError;
pub use agentelier_agent_models::{Model, ModelEdit, ModelSelection};
pub use agentelier_agent_runtime::{
    account::{AccountState, AccountUnavailable, LoginError},
    worker::{
        ChatEvent, ContextPhase, ContextStatus, SessionTarget, SubmitError,
        WorkerEvent as ConnectionEvent,
    },
};
pub use agentelier_bridge_delivery::{DeliveryError, WakeFailed};

pub fn check_login_directory(directory: &Path) -> Result<(), CredentialDirectoryError> {
    CredentialStore::check_directory(directory)
}
