#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod assistant;
#[cfg(feature = "brp")]
mod brp;
mod composer;
mod delete_dialog;
mod deletion;
mod directory;
mod history;
mod naming;
mod projects;
mod reading;
mod row_menu;
mod transcript;
mod workspace;

use agentelier_ui_chat_activity::ChatActivityPlugin;
use agentelier_ui_chat_session::{Chat, DraftView, SessionSystems, prepare, submit};
use agentelier_ui_model_controls::{ModelControls, ModelSelectionChanged};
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
                .join("gpt_space"),
        )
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
        app.insert_resource(DraftView {
            editor: composer_entity,
            picking: directory::picking,
            text: |world, field| {
                WidgetryTextFieldHeadless::text(world, field)
                    .unwrap_or_else(|error| panic!("Cannot read chat draft: {error}"))
            },
            restore: |world, field, draft| {
                WidgetryTextFieldHeadless::set_text_in_world(world, field, draft)
                    .unwrap_or_else(|error| panic!("Cannot restore chat draft: {error}"));
            },
        })
        .add_plugins(ChatActivityPlugin)
        .add_plugins(agentelier_ui_chat_session::SessionDirectoryPlugin::new(
            &self.0,
        ))
        .add_systems(
            Update,
            (
                bind_footer,
                transcript::render,
                transcript::show_progress.after(transcript::render),
            )
                .after(SessionSystems),
        );
        assistant::install(app);
        composer::install(app);
        delete_dialog::install(app);
        directory::install(app);
        history::install(app);
        reading::install(app);
        projects::install(app);
        naming::install(app);
        row_menu::install(app);
        #[cfg(feature = "brp")]
        brp::install(app);
    }
}

fn bind_footer(chat: Res<Chat>, mut fields: Query<&mut ModelControls, With<Footer>>) {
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
    let Some(selection) = chat.draft_selection_mut() else {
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
