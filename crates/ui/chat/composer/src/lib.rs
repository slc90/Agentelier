#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

#[cfg(feature = "brp")]
mod brp;
mod composer;
mod directory;
mod instructions;
mod panel;
mod readout;

use agentelier_ui_chat_session::DraftView;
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
            text: |world, field| {
                WidgetryTextFieldHeadless::text(world, field)
                    .unwrap_or_else(|error| panic!("Cannot read chat draft: {error}"))
            },
            restore: |world, field, draft| {
                WidgetryTextFieldHeadless::set_text_in_world(world, field, draft)
                    .unwrap_or_else(|error| panic!("Cannot restore chat draft: {error}"));
            },
        });
        composer::install(app);
        directory::install(app);
        instructions::install(app);
        panel::install(app);
        #[cfg(feature = "brp")]
        brp::install(app);
    }
}
