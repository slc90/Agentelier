#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

#[cfg(feature = "brp")]
mod brp;
mod projects;
mod workspace;

use agentelier_ui_chat_activity::ChatActivityPlugin;
use agentelier_ui_chat_composer::ComposerPlugin;
use agentelier_ui_chat_transcript::TranscriptPlugin;
use bevy::prelude::*;
use std::path::{Path, PathBuf};
pub use workspace::{chat_area, chat_sidebar};

pub struct ChatPlugin(PathBuf);

impl ChatPlugin {
    pub fn new(executable: &Path) -> Self {
        Self(
            executable
                .parent()
                .unwrap_or_else(|| panic!("Executable has no parent directory"))
                .join("gpt_space"),
        )
    }
}

impl Plugin for ChatPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(ComposerPlugin)
            .add_plugins(ChatActivityPlugin)
            .add_plugins(agentelier_ui_chat_session::SessionDirectoryPlugin::new(
                &self.0,
            ))
            .add_plugins(TranscriptPlugin);
        app.add_plugins(agentelier_ui_navigation_sessions::SessionsPlugin);
        projects::install(app);
        app.add_plugins(agentelier_ui_navigation_sidebar::SidebarPlugin);
        #[cfg(feature = "brp")]
        brp::install(app);
    }
}
