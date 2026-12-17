#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod attachments;
#[cfg(feature = "brp")]
mod brp;
mod completion;
mod composer;
mod directory;
mod draft_files;
mod draft_history;
mod file_paste;
mod panel;
mod questions;
mod readout;
mod stickers;

use agentelier_ui_chat_session::DraftView;
use bevy::prelude::*;
use bevy_widgetry::text_field::WidgetryTextFieldPlugin;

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
            save: draft_history::save,
            restore: draft_history::restore,
        });
        composer::install(app);
        completion::install(app);
        directory::install(app);
        draft_history::install(app);
        attachments::install(app);
        panel::install(app);
        stickers::install(app);
        questions::install(app);
        #[cfg(feature = "brp")]
        brp::install(app);
    }
}
