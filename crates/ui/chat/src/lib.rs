#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod assistant;
#[cfg(feature = "brp")]
mod brp;
mod cache;
mod composer;
mod delete_dialog;
mod deletion;
mod directory;
mod history;
mod naming;
mod projects;
mod reading;
mod replies;
mod row_menu;
mod titles;
mod transcript;
mod workspace;

use agentelier_bridge_connection::{
    MessageId, ProjectId, ProjectStore, Session, SessionId, SessionStore, SessionTarget,
    UserMessage,
};
use agentelier_ui_model_controls::{ModelControls, ModelSelectionChanged};
use agentelier_ui_runtime::{
    AgentHost, AgentHostSystems, ModelDefaults, ModelDirectory, ModelSelection,
};
pub use assistant::{ReplyAction, ReplyAssets};
use bevy::prelude::*;
use bevy_widgetry::text_field::{WidgetryTextFieldHeadless, WidgetryTextFieldPlugin};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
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

#[derive(Resource)]
struct Records {
    sessions: Arc<SessionStore>,
    projects: ProjectStore,
}

#[derive(Resource, Default)]
struct Chat {
    state: ChatState,
    cache: cache::SessionCache,
    feedback: String,
    directory_color: Option<Color>,
}

enum ChatState {
    Preparing {
        project_id: Option<ProjectId>,
        directory: Option<PathBuf>,
        selection: Option<ModelSelection>,
    },
    Open(SessionId),
}

impl Default for ChatState {
    fn default() -> Self {
        Self::Preparing {
            project_id: None,
            directory: None,
            selection: None,
        }
    }
}

impl Chat {
    fn open(&mut self, session: Arc<Session>) {
        self.state = ChatState::Open(session.id);
        self.cache.opened(session);
        self.directory_color = Some(directory::readout_color(self.directory_color));
    }

    fn selected(&self, id: SessionId) -> &Session {
        self.cache
            .get(id)
            .unwrap_or_else(|| panic!("Missing selected session {id}"))
    }

    fn session(&self) -> Option<&Session> {
        match &self.state {
            ChatState::Preparing { .. } => None,
            ChatState::Open(id) => Some(self.selected(*id)),
        }
    }

    fn selection(&self) -> Option<&ModelSelection> {
        match &self.state {
            ChatState::Open(id) => Some(&self.selected(*id).selection),
            ChatState::Preparing { selection, .. } => selection.as_ref(),
        }
    }

    fn feedback(&self) -> &str {
        self.session()
            .and_then(Session::send_restriction)
            .map_or(self.feedback.as_str(), |restriction| restriction.message())
    }
}

#[derive(Component)]
struct Footer;

#[derive(Component)]
struct Composer;

impl Plugin for ChatPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<WidgetryTextFieldPlugin>() {
            app.add_plugins(WidgetryTextFieldPlugin);
        }
        app.init_resource::<Chat>()
            .init_resource::<replies::Requests>()
            .insert_resource(Records {
                sessions: Arc::new(SessionStore::new(self.0.join("sessions"))),
                projects: ProjectStore::new(self.0.join("projects")),
            })
            .add_systems(
                Update,
                (
                    bind_footer,
                    transcript::render,
                    transcript::show_progress.after(transcript::render),
                )
                    .after(AgentHostSystems),
            );
        assistant::install(app);
        composer::install(app);
        delete_dialog::install(app);
        directory::install(app);
        history::install(app);
        reading::install(app);
        projects::install(app);
        naming::install(app);
        titles::install(app);
        row_menu::install(app);
        app.add_systems(
            Update,
            replies::receive
                .after(AgentHostSystems)
                .before(transcript::render),
        );
        #[cfg(feature = "brp")]
        brp::install(app);
    }
}

fn bind_footer(
    defaults: Res<ModelDefaults>,
    mut chat: ResMut<Chat>,
    mut fields: Query<&mut ModelControls, With<Footer>>,
) {
    if chat.selection().is_none()
        && defaults.0.is_some()
        && let ChatState::Preparing { selection, .. } = &mut chat.state
    {
        selection.clone_from(&defaults.0);
    }
    for mut field in &mut fields {
        if field.selection.as_ref() != chat.selection() {
            field.selection = chat.selection().cloned();
        }
        if field.read_only != chat.session().is_some() {
            field.read_only = chat.session().is_some();
        }
    }
}

fn edit_draft(
    event: On<ModelSelectionChanged>,
    mut chat: ResMut<Chat>,
    mut fields: Query<&mut ModelControls, With<Footer>>,
) {
    let ChatState::Preparing { selection, .. } = &mut chat.state else {
        return;
    };
    *selection = Some(event.selection.clone());
    if let Ok(mut field) = fields.get_mut(event.entity) {
        field.selection.clone_from(selection);
    }
}

fn composer_entity(world: &mut World) -> Option<Entity> {
    world
        .query_filtered::<Entity, With<Composer>>()
        .single(world)
        .ok()
}

fn navigation_composer(world: &mut World) -> Option<Entity> {
    if directory::picking(world) || world.resource::<AgentHost>().is_closing() {
        return None;
    }
    composer_entity(world)
}

fn prepare(world: &mut World, project_id: Option<ProjectId>) -> bool {
    let Some(field) = navigation_composer(world) else {
        return false;
    };
    let directory = match project_id {
        Some(id) => {
            let Some(project) = projects::get(world, id) else {
                return false;
            };
            project.default_directory.clone()
        }
        None => None,
    };
    show_draft(world, field, project_id, directory);
    true
}

fn show_draft(
    world: &mut World,
    field: Entity,
    project_id: Option<ProjectId>,
    directory: Option<PathBuf>,
) {
    world.resource_mut::<replies::Requests>().clear_settling();
    let defaults = world.resource::<ModelDefaults>().0.clone();
    history::remember_view(world, field);
    world
        .resource_mut::<reading::Reading>()
        .restore(reading::ReadingPosition::Bottom);
    let mut chat = world.resource_mut::<Chat>();
    chat.state = ChatState::Preparing {
        project_id,
        directory,
        selection: defaults,
    };
    chat.feedback.clear();
    WidgetryTextFieldHeadless::set_text_in_world(world, field, "")
        .unwrap_or_else(|error| panic!("Cannot clear chat draft: {error}"));
}

fn submit(world: &mut World) -> bool {
    if directory::picking(world)
        || world.resource::<AgentHost>().is_closing()
        || !matches!(world.resource::<ModelDirectory>(), ModelDirectory::Ready(_))
    {
        return false;
    }
    let Some(field) = composer_entity(world) else {
        return false;
    };
    let text = WidgetryTextFieldHeadless::text(world, field)
        .unwrap_or_else(|error| panic!("Cannot read chat input: {error}"));
    if text.trim().is_empty() {
        return false;
    }
    let chat = world.resource::<Chat>();
    if chat.selection().is_none() || chat.session().and_then(Session::send_restriction).is_some() {
        return false;
    }
    let prepared = match &chat.state {
        ChatState::Preparing {
            project_id,
            directory,
            selection,
        } => {
            match Session::prepare(
                *project_id,
                directory.clone(),
                selection
                    .clone()
                    .unwrap_or_else(|| panic!("Missing model selection")),
                &text,
            ) {
                Ok(session) => Some(Arc::new(session)),
                Err(reason) => {
                    world.resource_mut::<Chat>().feedback = format!("无法接纳消息：{reason}");
                    return false;
                }
            }
        }
        ChatState::Open(_) => None,
    };
    let target = match &prepared {
        Some(session) => SessionTarget::New(Arc::clone(session)),
        None => SessionTarget::Existing(
            chat.session()
                .unwrap_or_else(|| panic!("Missing open session"))
                .id,
        ),
    };
    let id = prepared
        .as_deref()
        .or_else(|| chat.session())
        .unwrap_or_else(|| panic!("Missing submitted session"))
        .id;
    let user = UserMessage {
        id: MessageId::new_v4(),
        text,
    };
    let result = world.resource::<AgentHost>().submit_chat(
        Arc::clone(&world.resource::<Records>().sessions),
        target,
        user.clone(),
    );
    if let Err(reason) = result {
        tracing::error!(session = %id, error = %reason, "无法提交聊天消息");
        world.resource_mut::<Chat>().feedback = format!("无法接纳消息：{reason}");
        return false;
    }
    world.resource_mut::<replies::Requests>().submit(id, user);
    if let Some(session) = prepared {
        world.resource_mut::<Chat>().open(session);
    }
    world.resource_mut::<Chat>().feedback.clear();
    WidgetryTextFieldHeadless::set_text_in_world(world, field, "")
        .unwrap_or_else(|reason| panic!("Cannot clear accepted message: {reason}"));
    world
        .resource_mut::<reading::Reading>()
        .restore(reading::ReadingPosition::Bottom);
    true
}
