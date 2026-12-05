#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod projects;
mod record_files;

pub use projects::{Project, ProjectId, ProjectStore};
