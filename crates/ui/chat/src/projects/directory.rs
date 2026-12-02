use super::{Projects, create::ProjectDialog};
use crate::{
    Records,
    history::{flat_button, label},
};
use agentelier_bridge_connection::{ProjectId, ProjectStore};
use agentelier_ui_runtime::{
    AgentHost, AgentHostSystems,
    window::{FinishWindowClosing, WindowClosePhase, fixed_window, modal},
};
use bevy::{
    prelude::*,
    text::LineBreak,
    ui_widgets::Activate,
    window::{
        CursorSystems, MonitorSelection, PrimaryWindow, WindowCloseRequested, WindowPosition,
    },
};
use bevy_widgetry::{
    button::WidgetryButton,
    file_dialog::{
        WidgetryFileDialog, WidgetryFileDialogAction, WidgetryFileDialogModality,
        WidgetryFileDialogMode, WidgetryFileDialogPlugin, WidgetryFileDialogResult,
        WidgetryFileDialogResultEvent, WidgetryFileDialogWindow,
    },
    path_display::display_path,
    scene::spawn_scene,
    text::WidgetryText,
    window::widgetry_window_target,
};
use std::path::PathBuf;
use tracing::{error, info};

#[cfg(feature = "brp")]
mod brp;

const WINDOW_SIZE: (u32, u32) = (520, 300);

#[derive(Component)]
struct DirectoryDialog {
    project_id: ProjectId,
    pending: Option<PathBuf>,
    picker: Option<Entity>,
    feedback: String,
}

#[derive(Component, FromTemplate)]
struct Fields {
    path: Entity,
    feedback: Entity,
}

pub(super) fn install(app: &mut App) {
    if !app.is_plugin_added::<WidgetryFileDialogPlugin>() {
        app.add_plugins(WidgetryFileDialogPlugin);
    }
    app.add_observer(selected)
        .add_systems(Update, (display, close_on_shutdown.after(AgentHostSystems)))
        .add_systems(
            Last,
            native_close
                .after(CursorSystems::Update)
                .before(FinishWindowClosing),
        );
    #[cfg(feature = "brp")]
    brp::install(app);
}

pub(super) fn editor_open(world: &mut World) -> bool {
    world
        .query_filtered::<Entity, Or<(With<ProjectDialog>, With<DirectoryDialog>)>>()
        .iter(world)
        .next()
        .is_some()
}

pub(super) fn open(world: &mut World, project_id: ProjectId) -> bool {
    if world.resource::<AgentHost>().is_closing() || editor_open(world) {
        return false;
    }
    let Some(project) = world.resource::<Projects>().get(project_id) else {
        return false;
    };
    let pending = project.default_directory.clone();
    let parent = world
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .single(world)
        .unwrap_or_else(|reason| panic!("Cannot find the primary window: {reason}"));
    spawn_scene(world, dialog(parent, project_id, pending))
        .unwrap_or_else(|reason| panic!("Cannot open the project directory dialog: {reason}"));
    true
}

fn dialog(parent: Entity, project_id: ProjectId, pending: Option<PathBuf>) -> impl Scene {
    bsn! {
        Name("ProjectDirectoryDialog")
        template(move |_| Ok(DirectoryDialog { project_id, pending: pending.clone(), picker: None, feedback: String::new() }))
        @modal(parent, "设置工作目录", WINDOW_SIZE, bsn_list! {
            Fields { path: #Path, feedback: #Feedback }
            Node { width: percent(100), height: percent(100), flex_direction: FlexDirection::Column, padding: UiRect::all(px(20)), row_gap: px(8) }
            Children [
                Text("默认工作目录") WidgetryText--
                #Path Name("ProjectDirectoryPath") Text("") WidgetryText TextLayout { linebreak: LineBreak::WordOrCharacter }
                Node { flex_grow: 1.0, min_height: px(0), overflow: Overflow::clip() }--
                Node { column_gap: px(8), flex_shrink: 0.0 }
                Children [
                    Name("ProjectDirectoryBrowse") @action_button("浏览", browse)--
                    Name("ProjectDirectoryClear") @action_button("清除", clear)
                ]--
                #Feedback Name("ProjectDirectoryFeedback") Text("") WidgetryText TextLayout { linebreak: LineBreak::WordOrCharacter }--
                Node { justify_content: JustifyContent::End, column_gap: px(8), flex_shrink: 0.0 }
                Children [
                    Name("ProjectDirectoryCancel") @action_button("取消", cancel)--
                    Name("ProjectDirectorySave") @WidgetryButton {
                        @children: {Some(Box::new(bsn_list! { @label("保存") }) as Box<dyn SceneList>)}
                    }
                    on(|_: On<Activate>, mut commands: Commands| commands.queue(|world: &mut World| { save(world); }))
                ]
            ]
        })
    }
}

fn action_button(title: &'static str, action: fn(&mut World) -> bool) -> impl Scene {
    bsn! {
        @flat_button(JustifyContent::Center, bsn_list! { @label(title) })
        Node { width: Val::Auto }
        on(move |_: On<Activate>, mut commands: Commands| commands.queue(move |world: &mut World| { action(world); }))
    }
}

fn display(
    dialogs: Query<&DirectoryDialog, Changed<DirectoryDialog>>,
    forms: Query<&Fields>,
    mut texts: Query<&mut Text>,
) {
    let Ok(dialog) = dialogs.single() else {
        return;
    };
    let form = forms
        .single()
        .unwrap_or_else(|reason| panic!("Missing project directory controls: {reason}"));
    let [mut path, mut feedback] = texts
        .get_many_mut([form.path, form.feedback])
        .unwrap_or_else(|reason| panic!("Missing project directory text: {reason}"));
    path.0 = dialog
        .pending
        .as_deref()
        .map_or_else(|| "未设置工作目录".into(), display_path);
    feedback.0.clone_from(&dialog.feedback);
}

fn editable(world: &mut World) -> Option<Entity> {
    if world.resource::<AgentHost>().is_closing() {
        return None;
    }
    let (root, dialog) = world
        .query_filtered::<(Entity, &DirectoryDialog), Without<WindowClosePhase>>()
        .single(world)
        .ok()?;
    dialog.picker.is_none().then_some(root)
}

fn dialog_mut(world: &mut World, root: Entity) -> Mut<'_, DirectoryDialog> {
    world
        .get_mut::<DirectoryDialog>(root)
        .unwrap_or_else(|| panic!("Missing project directory dialog {root}"))
}

fn browse(world: &mut World) -> bool {
    let Some(root) = editable(world) else {
        return false;
    };
    let fallback = match std::env::current_dir() {
        Ok(path) => path,
        Err(reason) => {
            dialog_mut(world, root).feedback = format!("无法打开目录选择窗口：{reason}");
            error!(error = %reason, "无法取得目录选择窗口的起始目录");
            return false;
        }
    };
    let initial = dialog_mut(world, root)
        .pending
        .clone()
        .unwrap_or_else(|| fallback.clone());
    let parent = widgetry_window_target(world, root)
        .unwrap_or_else(|| panic!("Missing project directory window"));
    let picker = spawn_scene(
        world,
        bsn! {
            Name("ProjectDirectoryPicker")
            @WidgetryFileDialog {
                @mode: {WidgetryFileDialogMode::PickDirectory},
                @initial_directory: {Some(initial)},
                @fallback_directory: {Some(fallback)},
                @storage_scope: {Some("project-directory".into())},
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
    .unwrap_or_else(|reason| panic!("Cannot open project directory picker: {reason}"));
    dialog_mut(world, root).picker = Some(picker);
    true
}

fn selected(event: On<WidgetryFileDialogResultEvent>, mut dialogs: Query<&mut DirectoryDialog>) {
    let Ok(mut dialog) = dialogs.single_mut() else {
        return;
    };
    if dialog.picker != Some(event.entity) {
        return;
    }
    dialog.picker = None;
    match &event.result {
        WidgetryFileDialogResult::Directory(path) => match ProjectStore::check_directory(path) {
            Ok(()) => {
                dialog.pending = Some(path.clone());
                dialog.feedback.clear();
                info!(project_id = %dialog.project_id, "已选取待保存的项目工作目录");
            }
            Err(reason) => {
                dialog.feedback = format!("无法使用所选目录：{reason}");
                error!(project_id = %dialog.project_id, error = %reason, "所选项目工作目录不可用");
            }
        },
        WidgetryFileDialogResult::Cancelled => {
            info!(project_id = %dialog.project_id, "已取消选择项目工作目录")
        }
        _ => panic!("The project directory picker returned a non-directory result"),
    }
}

fn clear(world: &mut World) -> bool {
    let Some(root) = editable(world) else {
        return false;
    };
    let mut dialog = dialog_mut(world, root);
    dialog.pending = None;
    dialog.feedback.clear();
    info!(project_id = %dialog.project_id, "已清除待保存的项目工作目录");
    true
}

fn save(world: &mut World) -> bool {
    let Some(root) = editable(world) else {
        return false;
    };
    let dialog = world
        .get::<DirectoryDialog>(root)
        .unwrap_or_else(|| panic!("Missing project directory dialog {root}"));
    let id = dialog.project_id;
    match world
        .resource::<Records>()
        .projects
        .set_default_directory(id, dialog.pending.clone())
    {
        Ok(project) => {
            world.resource_mut::<Projects>().replace(project);
            world.entity_mut(root).insert(WindowClosePhase::Requested);
            info!(project_id = %id, "已保存项目默认工作目录");
            true
        }
        Err(reason) => {
            dialog_mut(world, root).feedback = format!("无法保存工作目录：{reason}");
            error!(project_id = %id, error = %reason, "保存项目默认工作目录失败");
            false
        }
    }
}

fn cancel(world: &mut World) -> bool {
    let Some(root) = editable(world) else {
        return false;
    };
    world.entity_mut(root).insert(WindowClosePhase::Requested);
    info!("已取消编辑项目默认工作目录");
    true
}

fn native_close(mut requests: MessageReader<WindowCloseRequested>, mut commands: Commands) {
    for request in requests.read() {
        let native = request.window;
        commands.queue(move |world: &mut World| {
            if let Some(root) = editable(world)
                && widgetry_window_target(world, root) == Some(native)
            {
                cancel(world);
            }
        });
    }
}

fn close_on_shutdown(
    host: Res<AgentHost>,
    dialogs: Query<(Entity, &DirectoryDialog), Without<WindowClosePhase>>,
    mut commands: Commands,
) {
    if !host.is_closing() {
        return;
    }
    for (root, dialog) in &dialogs {
        if let Some(picker) = dialog.picker {
            WidgetryFileDialog::queue(&mut commands, picker, WidgetryFileDialogAction::Cancel);
        } else {
            commands.entity(root).insert(WindowClosePhase::Requested);
        }
    }
}
