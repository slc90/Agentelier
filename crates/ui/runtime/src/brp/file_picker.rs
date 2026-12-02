use super::{BrpEntity, track_named_entities};
use bevy::prelude::*;
use bevy_widgetry::window::widgetry_window_target;

pub fn track_file_picker(app: &mut App, scope: &'static str, root_name: &'static str) {
    track_named_entities(app, scope, &[(root_name, "window.root")]);
    app.add_systems(
        Last,
        move |nodes: Query<
            (Entity, &Name),
            Or<(Added<Name>, Added<ChildOf>, Added<UiTargetCamera>)>,
        >,
              names: Query<&Name>,
              parents: Query<&ChildOf>,
              mut commands: Commands| {
            for (entity, name) in &nodes {
                if name.as_str() == root_name {
                    commands.queue(move |world: &mut World| {
                        if let Some(native) = widgetry_window_target(world, entity) {
                            world
                                .entity_mut(native)
                                .insert(BrpEntity::new(scope, "window.native"));
                        }
                    });
                    continue;
                }
                let key = match name.as_str() {
                    "FileDialogPath" => "path",
                    "FileDialogSearch" => "search",
                    "FileDialogEntries" => "entries",
                    "FileDialogSidebar" => "locations",
                    "FileDialogStatus" => "status",
                    "FileDialogBack" => "back",
                    "FileDialogForward" => "forward",
                    "FileDialogUp" => "up",
                    "FileDialogRefresh" => "refresh",
                    "FileDialogConfirm" => "confirm",
                    "FileDialogCancel" => "cancel",
                    _ => continue,
                };
                if parents.iter_ancestors(entity).any(|ancestor| {
                    names
                        .get(ancestor)
                        .is_ok_and(|name| name.as_str() == root_name)
                }) {
                    commands.entity(entity).insert(BrpEntity::new(scope, key));
                }
            }
        },
    );
}
