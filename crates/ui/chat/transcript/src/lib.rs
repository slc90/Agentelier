#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod artifact_action;
mod artifact_animation;
mod artifact_audio;
mod artifact_canvas;
mod artifact_canvas3d;
mod artifact_choice;
mod artifact_export;
mod artifact_image;
mod artifact_number;
mod artifact_playback;
mod artifact_reply;
mod artifact_slider;
mod artifact_state;
mod artifact_text;
mod artifacts;
mod assistant;
mod attachments;
mod body;
#[cfg(feature = "brp")]
mod brp;
mod copy;
mod image_decode;
mod image_editor;
mod image_window;
mod projection;
mod reading;
mod row_window;
mod screenshots;
mod status;
mod transcript;

use agentelier_ui_chat_session::SessionSystems;
use bevy::prelude::*;

pub use transcript::scene;

pub struct TranscriptPlugin;

impl Plugin for TranscriptPlugin {
    fn build(&self, app: &mut App) {
        agentelier_markdown::install(app);
        app.add_systems(
            Update,
            (
                transcript::render,
                transcript::show_progress,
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
        attachments::install(app);
        image_window::install(app);
        screenshots::install(app);
        image_editor::install(app);
        artifact_image::install(app);
        artifact_audio::install(app);
        artifact_action::install(app);
        artifact_canvas::install(app);
        artifact_canvas3d::install(app);
        artifact_state::install(app);
        artifact_choice::install(app);
        artifact_number::install(app);
        artifact_reply::install(app);
        artifact_slider::install(app);
        artifact_text::install(app);
        artifact_export::install(app);
        reading::install(app);
        status::install(app);
        #[cfg(feature = "brp")]
        brp::install(app);
    }
}
