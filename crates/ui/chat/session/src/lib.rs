#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

pub mod archive;
#[cfg(feature = "brp")]
mod brp;
mod cache;
pub mod deletion;
mod history;
pub mod projects;
mod record_editor;
mod records;
mod replies;
mod reply_artifact_states;
mod selection;
mod slider_values;
mod status;
mod titles;
mod view;

use agentelier_bridge_connection::{ProjectStore, SessionStore};
use agentelier_ui_agent_host::{AgentHostSystems, ReplyArtifactView};
use bevy::prelude::*;
use std::{path::Path, sync::Arc};

pub use history::History;
pub use projects::Projects;
pub use record_editor::{
    DeleteRequest, NameRequest, ProjectDirectoryRequest, ProjectRemoved, RecordEditor,
    RecordTarget, editor_open,
};
pub use records::Records;
pub use reply_artifact_states::{
    ReplyArtifactStateWrite, ReplyArtifactStateWrites, ReplyArtifactWriteResult,
};
pub use selection::{
    Chat, ChatState, archive as archive_session, open, open_work_log, prepare, rename,
    set_subagent_selection, submit, submit_microphone,
};
pub use slider_values::SliderValueWrites;
pub use status::{CacheTokens, ContextTokens, InputCache, StatusReport, show_status};
pub use titles::NamingRequests;
pub use view::{
    AudioPreview, ChatDraft, Composer, DraftAttachment, DraftAttachments, DraftFile, DraftFileKind,
    DraftSnapshot, DraftView, FileSnapshot, ReadingPosition, ReadingView, SavedDraft,
    ScreenshotThumbnail, TranscriptBackdrop, address_scene, audio_preview, document_size,
    image_thumbnail, screenshot_thumbnail,
};

#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SessionSystems;

pub struct SessionDirectoryPlugin {
    projects: Arc<ProjectStore>,
    sessions: Arc<SessionStore>,
}

impl SessionDirectoryPlugin {
    pub fn new(root: &Path) -> Self {
        Self {
            projects: Arc::new(ProjectStore::new(root.join("projects"))),
            sessions: Arc::new(SessionStore::new(root.join("sessions"))),
        }
    }

    pub fn project_store(&self) -> Arc<ProjectStore> {
        Arc::clone(&self.projects)
    }

    pub fn session_store(&self) -> Arc<SessionStore> {
        Arc::clone(&self.sessions)
    }
}

impl Plugin for SessionDirectoryPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Records::new(self.session_store(), self.project_store()))
            .insert_resource(ReplyArtifactView {
                version: selection::active_artifact_version,
            })
            .init_resource::<History>()
            .init_resource::<Projects>()
            .init_resource::<Chat>()
            .init_resource::<view::SessionViews>()
            .init_resource::<NamingRequests>()
            .init_resource::<SliderValueWrites>()
            .init_resource::<ReplyArtifactStateWrites>()
            .add_message::<ReplyArtifactWriteResult>()
            .add_message::<ProjectRemoved>()
            .add_systems(PostStartup, selection::restore_feedback)
            .add_systems(
                Update,
                (
                    slider_values::before_shutdown,
                    reply_artifact_states::before_shutdown,
                )
                    .chain()
                    .before(AgentHostSystems),
            )
            .add_systems(
                Update,
                (
                    replies::receive,
                    replies::refresh_background,
                    titles::receive,
                    selection::poll_open,
                    selection::set_default_selection,
                    slider_values::submit,
                    reply_artifact_states::submit,
                )
                    .chain()
                    .in_set(SessionSystems)
                    .after(AgentHostSystems),
            )
            .add_systems(Startup, (history::load, projects::load));
        archive::install(app);
        #[cfg(feature = "brp")]
        brp::install(app);
    }
}
