#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

pub mod archive;
mod history;
pub mod projects;
mod records;

use bevy::prelude::*;
use std::{path::Path, path::PathBuf};

pub use history::History;
pub use projects::Projects;
pub use records::Records;

pub struct SessionDirectoryPlugin(PathBuf);

impl SessionDirectoryPlugin {
    pub fn new(root: &Path) -> Self {
        Self(root.to_path_buf())
    }
}

impl Plugin for SessionDirectoryPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Records::new(&self.0))
            .init_resource::<History>()
            .init_resource::<Projects>()
            .add_systems(Startup, (history::load, projects::load));
        archive::install(app);
    }
}
