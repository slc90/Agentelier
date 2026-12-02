use crate::{Chat, ChatState, history::flat_button};
use agentelier_bridge_connection::ProjectStore;
use agentelier_ui_runtime::{AgentHost, window::fixed_window};
use bevy::{
    prelude::*,
    ui::InteractionDisabled,
    ui_widgets::Activate,
    window::{MonitorSelection, PrimaryWindow, WindowPosition},
};
use bevy_widgetry::{
    file_dialog::{
        WidgetryFileDialog, WidgetryFileDialogAction, WidgetryFileDialogModality,
        WidgetryFileDialogMode, WidgetryFileDialogResult, WidgetryFileDialogResultEvent,
        WidgetryFileDialogWindow,
    },
    icon::WidgetryIcon,
    path_display::display_path,
    scene::spawn_scene,
    text::WidgetryText,
};
use bevy_widgetry_asset::BuiltinIcon;
use std::path::PathBuf;

#[derive(Resource, Default)]
struct DraftPicker(Option<Entity>);

#[derive(Component)]
struct PathLabel;

#[derive(Component)]
struct Browse;

#[derive(Component)]
struct Clear;

pub(super) fn install(app: &mut App) {
    app.init_resource::<DraftPicker>()
        .add_observer(selected)
        .add_systems(Update, (display, close_on_shutdown));
    #[cfg(feature = "brp")]
    {
        use agentelier_ui_runtime::brp::{
            Request, register_method, track_file_picker, track_named_entities,
        };
        track_named_entities(
            app,
            "chat",
            &[
                ("ChatBrowseDirectory", "draft.browse"),
                ("ChatClearDirectory", "draft.clear"),
            ],
        );
        track_file_picker(app, "chat.directory.picker", "ChatDirectoryPicker");
        register_method(
            app,
            "chat_browse_directory",
            "Choose the working directory for this chat draft.",
            |In(params): Request, world: &mut World| {
                params?;
                Ok(browse(world))
            },
        );
        register_method(
            app,
            "chat_clear_directory",
            "Clear the working directory for this chat draft.",
            |In(params): Request, world: &mut World| {
                params?;
                Ok(clear(world))
            },
        );
    }
}

pub(super) fn scene() -> impl Scene {
    bsn! {
        Node { min_width: px(0), align_items: AlignItems::Center, column_gap: px(4), flex_shrink: 1.0 }
        Children [
            Name("ChatBrowseDirectory") template(|_| Ok(Browse))
            @flat_button(JustifyContent::End, bsn_list! {
                Name("ChatDraftDirectory") template(|_| Ok(PathLabel))
                Text("未设置工作目录") WidgetryText
                TextLayout { justify: bevy::text::Justify::Right, linebreak: bevy::text::LineBreak::NoWrap }
            })
            Node { min_width: px(0), width: Val::Auto, flex_shrink: 1.0 }
            template(|_| Ok(AccessibleLabel::new("选择工作目录")))
            on(|_: On<Activate>, mut commands: Commands| commands.queue(|world: &mut World| { browse(world); }))--
            Name("ChatClearDirectory") template(|_| Ok(Clear))
            @flat_button(JustifyContent::Center, bsn_list! {
                @WidgetryIcon { @path: {BuiltinIcon::WindowClose.path()}, @max_size: {Some(UVec2::splat(16))} }
                Node { width: px(16), height: px(16), flex_shrink: 0.0 }
                template(|_| Ok(Pickable::IGNORE))
            })
            Node { width: px(32), height: px(32), padding: UiRect::ZERO, display: Display::None }
            template(|_| Ok(AccessibleLabel::new("清除工作目录")))
            on(|_: On<Activate>, mut commands: Commands| commands.queue(|world: &mut World| { clear(world); }))
        ]
    }
}

fn display(
    chat: Res<Chat>,
    mut labels: Query<(Ref<PathLabel>, &mut Text)>,
    browse: Query<(Entity, Has<InteractionDisabled>), With<Browse>>,
    mut clears: Query<&mut Node, With<Clear>>,
    mut commands: Commands,
) {
    let (directory, read_only) = match &chat.state {
        ChatState::Preparing { directory, .. } => (directory, false),
        ChatState::Open(id) => (&chat.selected(*id).directory, true),
    };
    for (marker, mut label) in &mut labels {
        if chat.is_changed() || marker.is_added() {
            label.0 = directory
                .as_deref()
                .map_or_else(|| "未设置工作目录".into(), display_path);
        }
    }
    for (entity, disabled) in &browse {
        if disabled != read_only {
            if read_only {
                commands.entity(entity).insert(InteractionDisabled);
            } else {
                commands.entity(entity).remove::<InteractionDisabled>();
            }
        }
    }
    for mut clear in &mut clears {
        clear
            .reborrow()
            .map_unchanged(|node| &mut node.display)
            .set_if_neq(if !read_only && directory.is_some() {
                Display::Flex
            } else {
                Display::None
            });
    }
}

pub(super) fn picking(world: &World) -> bool {
    world.resource::<DraftPicker>().0.is_some()
}

fn browse(world: &mut World) -> bool {
    let ChatState::Preparing { directory, .. } = &world.resource::<Chat>().state else {
        return false;
    };
    if world.resource::<AgentHost>().is_closing() || picking(world) {
        return false;
    }
    let directory = directory.clone();
    let parent = world
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .single(world)
        .unwrap_or_else(|reason| panic!("Missing primary window: {reason}"));
    match open_picker(
        world,
        parent,
        directory,
        "ChatDirectoryPicker",
        "chat-directory",
    ) {
        Ok(picker) => {
            world.resource_mut::<DraftPicker>().0 = Some(picker);
            true
        }
        Err(reason) => {
            world.resource_mut::<Chat>().feedback = format!("无法打开目录选择窗口：{reason}");
            tracing::error!(error = %reason, "无法取得会话目录选择窗口的起始目录");
            false
        }
    }
}

pub(super) fn open_picker(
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

fn selected(
    event: On<WidgetryFileDialogResultEvent>,
    mut picker: ResMut<DraftPicker>,
    mut chat: ResMut<Chat>,
) {
    if picker.0 != Some(event.entity) {
        return;
    }
    picker.0 = None;
    let ChatState::Preparing { directory, .. } = &mut chat.state else {
        unreachable!("Chat draft changed while choosing its directory");
    };
    match &event.result {
        WidgetryFileDialogResult::Directory(path) => match ProjectStore::check_directory(path) {
            Ok(()) => {
                *directory = Some(path.clone());
                chat.feedback.clear();
            }
            Err(reason) => {
                chat.feedback = format!("无法使用所选目录：{reason}。请重新选择或清除工作目录");
                tracing::error!(error = %reason, "所选会话工作目录不可用");
            }
        },
        WidgetryFileDialogResult::Cancelled => {}
        _ => panic!("The chat directory picker returned a non-directory result"),
    }
}

fn clear(world: &mut World) -> bool {
    if world.resource::<AgentHost>().is_closing() || picking(world) {
        return false;
    }
    let mut chat = world.resource_mut::<Chat>();
    let ChatState::Preparing { directory, .. } = &mut chat.state else {
        return false;
    };
    *directory = None;
    chat.feedback.clear();
    true
}

fn close_on_shutdown(host: Res<AgentHost>, picker: Res<DraftPicker>, mut commands: Commands) {
    if host.is_closing()
        && let Some(entity) = picker.0
    {
        WidgetryFileDialog::queue(&mut commands, entity, WidgetryFileDialogAction::Cancel);
    }
}
