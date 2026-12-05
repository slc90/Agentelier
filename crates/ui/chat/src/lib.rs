#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod assistant;
#[cfg(feature = "brp")]
mod brp;
mod delete_dialog;
mod deletion;
mod history;
mod naming;
mod projects;
mod reading;
mod row_menu;
mod transcript;
mod workspace;

use agentelier_ui_chat_activity::ChatActivityPlugin;
use agentelier_ui_chat_composer::ComposerPlugin;
use agentelier_ui_chat_session::SessionSystems;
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
            .add_systems(
                Update,
                (
                    transcript::render,
                    transcript::show_progress.after(transcript::render),
                )
                    .after(SessionSystems),
            );
        assistant::install(app);
        delete_dialog::install(app);
        history::install(app);
        reading::install(app);
        projects::install(app);
        naming::install(app);
        row_menu::install(app);
        #[cfg(feature = "brp")]
        brp::install(app);
    }
}
