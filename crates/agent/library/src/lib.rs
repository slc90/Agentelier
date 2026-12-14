#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod builtins;
mod catalog;
mod change;
mod collection;
mod paths;

pub use change::{Source, SpaceChange};
pub use collection::{Details, Space, SpacePage, SpaceQuery};

pub use paths::{COLLECTION, PREFIX, resolve};
