#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod project_context;
mod projects;
mod record_files;

pub use project_context::{DiscoveredInstructions, InstructionLoadError, InstructionSource};
pub use projects::{Project, ProjectId, ProjectStore};
