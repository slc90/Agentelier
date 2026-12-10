#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

#[cfg(feature = "brp")]
mod brp;
mod completion;
mod composer;
mod directory;
mod draft_files;
mod file_paste;
mod panel;
mod readout;

use agentelier_ui_chat_session::{ChatDraft, DraftView};
use bevy::prelude::*;
use bevy_widgetry::text_field::{WidgetryTextFieldHeadless, WidgetryTextFieldPlugin};

pub use panel::scene;

pub struct ComposerPlugin;

impl Plugin for ComposerPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<WidgetryTextFieldPlugin>() {
            app.add_plugins(WidgetryTextFieldPlugin);
        }
        app.insert_resource(DraftView {
            editor: composer::composer_entity,
            picking: directory::picking,
            capture: |world, field| ChatDraft {
                text: WidgetryTextFieldHeadless::text(world, field)
                    .unwrap_or_else(|error| panic!("Cannot read chat draft: {error}")),
                files: world.resource::<draft_files::DraftFiles>().0.clone(),
            },
            restore: |world, field, draft| {
                world
                    .resource_mut::<completion::ReferenceCompletion>()
                    .reset();
                world.resource_mut::<draft_files::DraftFiles>().0 = draft.files;
                WidgetryTextFieldHeadless::set_text_in_world(world, field, draft.text)
                    .unwrap_or_else(|error| panic!("Cannot restore chat draft: {error}"));
            },
        });
        composer::install(app);
        completion::install(app);
        directory::install(app);
        file_paste::install(app);
        draft_files::install(app);
        panel::install(app);
        #[cfg(feature = "brp")]
        brp::install(app);
    }
}
