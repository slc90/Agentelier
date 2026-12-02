#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

#[cfg(feature = "brp")]
mod brp;
mod composer;
mod history;
mod projects;
mod replies;
mod transcript;
mod workspace;

use agentelier_bridge_connection::{ProjectStore, Session, SessionStore};
use agentelier_ui_model_controls::{ModelControls, ModelSelectionChanged};
use agentelier_ui_runtime::{
    AgentHost, AgentHostSystems, ModelDefaults, ModelDirectory, ModelSelection,
};
use bevy::prelude::*;
use bevy_widgetry::text_field::{WidgetryTextFieldHeadless, WidgetryTextFieldPlugin};
use std::path::{Path, PathBuf};
pub use workspace::{chat_area, chat_sidebar};

pub struct ChatPlugin(PathBuf);

impl ChatPlugin {
    pub fn new(executable: &Path) -> Self {
        Self(
            executable
                .parent()
                .unwrap_or_else(|| panic!("Executable has no parent directory"))
                .to_owned(),
        )
    }
}

#[derive(Resource)]
struct Records {
    sessions: SessionStore,
    projects: ProjectStore,
}

#[derive(Resource, Default)]
struct Chat {
    draft_selection: Option<ModelSelection>,
    active: Option<Session>,
    feedback: String,
}

impl Chat {
    fn selection(&self) -> Option<&ModelSelection> {
        match &self.active {
            Some(session) => Some(&session.selection),
            None => self.draft_selection.as_ref(),
        }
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
                sessions: SessionStore::new(self.0.join("sessions")),
                projects: ProjectStore::new(self.0.join("projects")),
            })
            .add_systems(
                Update,
                (bind_footer, transcript::render).after(AgentHostSystems),
            );
        composer::install(app);
        history::install(app);
        projects::install(app);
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
    if chat.active.is_none() && chat.draft_selection.is_none() && defaults.0.is_some() {
        chat.draft_selection.clone_from(&defaults.0);
    }
    for mut field in &mut fields {
        if field.selection.as_ref() != chat.selection() {
            field.selection = chat.selection().cloned();
        }
        if field.read_only != chat.active.is_some() {
            field.read_only = chat.active.is_some();
        }
    }
}

fn edit_draft(
    event: On<ModelSelectionChanged>,
    mut chat: ResMut<Chat>,
    mut fields: Query<&mut ModelControls, With<Footer>>,
) {
    if chat.active.is_some() {
        return;
    }
    chat.draft_selection = Some(event.selection.clone());
    if let Ok(mut field) = fields.get_mut(event.entity) {
        field.selection.clone_from(&chat.draft_selection);
    }
}

fn composer_entity(world: &mut World) -> Option<Entity> {
    world
        .query_filtered::<Entity, With<Composer>>()
        .single(world)
        .ok()
}

fn prepare(world: &mut World) -> bool {
    if world.resource::<AgentHost>().is_closing() {
        return false;
    }
    let Some(field) = composer_entity(world) else {
        return false;
    };
    let defaults = world.resource::<ModelDefaults>().0.clone();
    history::remember_draft(world, field);
    *world.resource_mut::<Chat>() = Chat {
        draft_selection: defaults,
        ..default()
    };
    WidgetryTextFieldHeadless::set_text_in_world(world, field, "")
        .unwrap_or_else(|error| panic!("Cannot clear chat draft: {error}"));
    true
}

fn submit(world: &mut World) -> bool {
    if world.resource::<AgentHost>().is_closing()
        || !matches!(world.resource::<ModelDirectory>(), ModelDirectory::Ready(_))
    {
        return false;
    }
    let chat = world.resource::<Chat>();
    if chat
        .active
        .as_ref()
        .is_some_and(|session| world.resource::<replies::Requests>().contains(session.id))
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
    let records = &world.resource::<Records>().sessions;
    let chat = world.resource::<Chat>();
    let result = match &chat.active {
        Some(session) => records.accept_next(session, text),
        None => {
            let Some(selection) = chat.draft_selection.clone() else {
                return false;
            };
            records.accept_first(selection, text)
        }
    };
    let session = match result {
        Ok(session) => session,
        Err(reason) => {
            world.resource_mut::<Chat>().feedback = format!("无法接纳消息：{reason}");
            return false;
        }
    };
    replies::start(world, session);
    WidgetryTextFieldHeadless::set_text_in_world(world, field, "")
        .unwrap_or_else(|reason| panic!("Cannot clear accepted message: {reason}"));
    true
}
