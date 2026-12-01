#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

#[cfg(feature = "brp")]
mod brp;
mod composer;
mod workspace;

use agentelier_ui_model_controls::{ModelControls, ModelSelectionChanged};
use agentelier_ui_runtime::{
    AgentHost, AgentHostSystems, ModelDefaults, ModelDirectory, ModelSelection,
};
use bevy::prelude::*;
use bevy_widgetry::text_field::{WidgetryTextFieldHeadless, WidgetryTextFieldPlugin};
pub use workspace::{chat_area, chat_sidebar};

pub struct ChatPlugin;

#[derive(Resource, Default)]
struct Chat {
    draft_selection: Option<ModelSelection>,
}

#[derive(Component)]
struct Footer;

#[derive(Component)]
struct Composer;

#[derive(Event)]
pub struct DraftSubmitted {
    pub selection: ModelSelection,
    pub text: String,
}

impl Plugin for ChatPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<WidgetryTextFieldPlugin>() {
            app.add_plugins(WidgetryTextFieldPlugin);
        }
        app.init_resource::<Chat>()
            .add_systems(Update, bind_footer.after(AgentHostSystems));
        composer::install(app);
        #[cfg(feature = "brp")]
        brp::install(app);
    }
}

fn bind_footer(
    defaults: Res<ModelDefaults>,
    mut chat: ResMut<Chat>,
    mut fields: Query<&mut ModelControls, With<Footer>>,
) {
    if chat.draft_selection.is_none() && defaults.0.is_some() {
        chat.draft_selection.clone_from(&defaults.0);
    }
    for mut field in &mut fields {
        if field.selection != chat.draft_selection {
            field.selection.clone_from(&chat.draft_selection);
        }
    }
}

fn edit_draft(
    event: On<ModelSelectionChanged>,
    mut chat: ResMut<Chat>,
    mut fields: Query<&mut ModelControls, With<Footer>>,
) {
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
    world.resource_mut::<Chat>().draft_selection = defaults;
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
    let Some(selection) = world.resource::<Chat>().draft_selection.clone() else {
        return false;
    };
    let Some(field) = composer_entity(world) else {
        return false;
    };
    let text = WidgetryTextFieldHeadless::text(world, field)
        .unwrap_or_else(|error| panic!("Cannot read chat input: {error}"));
    if text.trim().is_empty() {
        return false;
    }
    world.trigger(DraftSubmitted { selection, text });
    true
}
