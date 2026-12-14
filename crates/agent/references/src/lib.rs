#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod chat_files;
mod reference_text;

pub use chat_files::{
    ChatFileCandidate, ChatFileQuery, ChatFileScope, ChatFileUpdate, FileCatalogs,
    FileQueryListener, FileReference, FileReferenceError,
};
pub use reference_text::ReferenceText;
