use super::fixed_window;
use bevy::{
    prelude::*,
    window::{MonitorSelection, WindowPosition},
};
use bevy_widgetry::{
    file_dialog::{
        WidgetryFileDialog, WidgetryFileDialogModality, WidgetryFileDialogMode,
        WidgetryFileDialogWindow,
    },
    scene::spawn_scene,
};
use std::path::PathBuf;

pub fn open_folder_picker(
    world: &mut World,
    parent: Entity,
    initial: Option<PathBuf>,
    name: &'static str,
    scope: &'static str,
) -> std::io::Result<Entity> {
    let fallback = std::env::current_dir()?;
    let initial = initial.unwrap_or_else(|| fallback.clone());
    let picker = spawn_scene(
        world,
        bsn! {
            Name(name)
            @WidgetryFileDialog {
                @mode: {WidgetryFileDialogMode::PickDirectory},
                @initial_directory: {Some(initial)},
                @fallback_directory: {Some(fallback)},
                @storage_scope: {Some(scope.into())},
                @window: {Some(WidgetryFileDialogWindow {
                    native: fixed_window(Window {
                        title: "选择工作目录".into(),
                        position: WindowPosition::Centered(MonitorSelection::Current),
                        ..WidgetryFileDialogWindow::default().native
                    }),
                    parent: Some(parent),
                    modality: WidgetryFileDialogModality::Modal,
                })},
            }
        },
    )
    .unwrap_or_else(|reason| panic!("Cannot open working directory picker: {reason}"));
    Ok(picker)
}
