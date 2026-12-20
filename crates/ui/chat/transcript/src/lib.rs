#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod artifact_audio;
mod artifact_export;
mod artifact_image;
mod artifact_playback;
mod artifacts;
mod assistant;
mod attachments;
mod body;
#[cfg(feature = "brp")]
mod brp;
mod citations;
mod copy;
mod projection;
mod reading;
mod row_window;
mod screenshots;
mod selection;
mod status;
mod transcript;
mod work_log;
mod writing;

use agentelier_ui_chat_session::SessionSystems;
use bevy::prelude::*;

pub use transcript::scene;
pub use work_log::tool_action;

pub struct TranscriptPlugin;

impl Plugin for TranscriptPlugin {
    fn build(&self, app: &mut App) {
        agentelier_markdown::install(app);
        app.add_observer(selection::observe_press);
        app.add_systems(
            Update,
            (
                transcript::render,
                transcript::show_progress.before(agentelier_ui_chat_interactive::MountInteractive),
                copy::visibility,
            )
                .chain()
                .after(SessionSystems),
        );
        app.add_systems(
            PostUpdate,
            body::fit_text
                .after(bevy::ui::UiSystems::Content)
                .before(bevy::ui::UiSystems::Layout),
        );
        assistant::install(app);
        work_log::install(app);
        attachments::install(app);
        app.add_plugins(agentelier_ui_chat_images::ChatImagesPlugin);
        screenshots::install(app);
        artifact_image::install(app);
        artifact_audio::install(app);
        app.add_plugins(agentelier_ui_chat_interactive::InteractiveRepliesPlugin);
        artifact_export::install(app);
        reading::install(app);
        writing::install(app);
        status::install(app);
        #[cfg(feature = "brp")]
        brp::install(app);
    }
}
