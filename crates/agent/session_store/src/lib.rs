#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod sessions;

pub use sessions::AttachmentCopy;
pub use sessions::{
    ContextEvent, ContextSource, HistoryMessage, MessageId, NameSource, Reply, ReplyStatus,
    ResponseResult, SendRestriction, Session, SessionId, SessionStore, SessionSummary, Turn,
    TurnId, UserMessage, expect_execution,
};
