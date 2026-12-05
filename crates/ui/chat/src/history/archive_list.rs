use agentelier_ui_chat_session::archive::{ArchiveDeleteRequested, ArchiveResult, ArchiveSystems};
use bevy::prelude::*;

pub(super) fn install(app: &mut App) {
    app.add_systems(PostUpdate, open_confirmation.in_set(ArchiveSystems::Apply));
}

fn open_confirmation(mut requests: MessageReader<ArchiveDeleteRequested>, mut commands: Commands) {
    for &ArchiveDeleteRequested { window, id } in requests.read() {
        commands.queue(move |world: &mut World| {
            let result = bevy_widgetry::window::widgetry_window_target(world, window)
                .ok_or_else(|| "归档管理窗口已关闭。".to_owned())
                .and_then(|parent| {
                    crate::delete_dialog::open(world, crate::row_menu::Target::Session(id), parent)
                });
            world.write_message(ArchiveResult { window, id, result });
        });
    }
}
