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
mod selection;
mod slider_values;
mod titles;
mod view;

use agentelier_bridge_connection::SessionStore;
use agentelier_ui_agent_host::AgentHostSystems;
use bevy::prelude::*;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

pub use history::History;
pub use projects::Projects;
pub use record_editor::{
    DeleteRequest, NameRequest, ProjectDirectoryRequest, ProjectRemoved, RecordEditor,
    RecordTarget, editor_open,
};
pub use records::Records;
pub use selection::{Chat, ChatState, archive as archive_session, open, prepare, rename, submit};
pub use slider_values::SliderValueWrites;
pub use titles::NamingRequests;
pub use view::{DraftView, ReadingPosition, ReadingView};

#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SessionSystems;

pub struct SessionDirectoryPlugin {
    root: PathBuf,
    sessions: Arc<SessionStore>,
}

impl SessionDirectoryPlugin {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            sessions: Arc::new(SessionStore::new(root.join("sessions"))),
        }
    }

    pub fn session_store(&self) -> Arc<SessionStore> {
        Arc::clone(&self.sessions)
    }
}

impl Plugin for SessionDirectoryPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Records::new(&self.root, self.session_store()))
            .init_resource::<History>()
            .init_resource::<Projects>()
            .init_resource::<Chat>()
            .init_resource::<view::SessionViews>()
            .init_resource::<NamingRequests>()
            .init_resource::<SliderValueWrites>()
            .add_message::<ProjectRemoved>()
            .add_systems(PostStartup, selection::restore_feedback)
            .add_systems(
                Update,
                slider_values::before_shutdown.before(AgentHostSystems),
            )
            .add_systems(
                Update,
                (
                    replies::receive,
                    replies::refresh_background,
                    titles::receive,
                    selection::set_default_selection,
                    slider_values::submit,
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
