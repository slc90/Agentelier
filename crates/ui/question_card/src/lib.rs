#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod card;
mod cord;
pub use agentelier_bridge_connection::{Answer, Answers, Choice, Question, QuestionSet};
pub use card::{Action, QuestionCard, Submitted, apply};
pub use cord::PullCord;
