use crate::history::flat_button;
use agentelier_bridge_connection::ProjectStore;
use agentelier_ui_agent_host::AgentHost;
use agentelier_ui_chat_session::{Chat, ChatState};
use agentelier_ui_runtime::window::fixed_window;
use bevy::{
    prelude::*,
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

const DIRECTORY_COLORS: [Color; 8] = [
    Color::srgb_u8(0xce, 0xb9, 0xed),
    Color::srgb_u8(0xb2, 0xd7, 0xb2),
    Color::srgb_u8(0xad, 0xd4, 0xf4),
    Color::srgb_u8(0xff, 0xcd, 0xa6),
    Color::srgb_u8(0xf3, 0xb9, 0xd2),
    Color::srgb_u8(0xf3, 0xda, 0xa1),
    Color::srgb_u8(0x9e, 0xdd, 0xd7),
    Color::srgb_u8(0xc3, 0xca, 0xf6),
];

fn readout_color(previous: Option<Color>) -> Color {
    loop {
        let random = getrandom::u32()
            .unwrap_or_else(|error| panic!("Cannot select a directory color: {error}"));
        let color = DIRECTORY_COLORS[random as usize % DIRECTORY_COLORS.len()];
        if Some(color) != previous {
            return color;
        }
    }
}

#[derive(Resource, Default)]
struct DraftPicker(Option<Entity>);

#[derive(Component)]
struct PathLabel;

#[derive(Component)]
enum DirectoryControl {
    Browse,
    Clear,
    Readout,
}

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
        Node { min_width: px(0), align_items: AlignItems::Center, column_gap: px(4), overflow: Overflow::clip() }
        Children [
            Name("ChatBrowseDirectory") template(|_| Ok(DirectoryControl::Browse))
            @flat_button(JustifyContent::End, bsn_list! {
                Name("ChatDraftDirectory") template(|_| Ok(PathLabel))
                Text("未设置工作目录") WidgetryText
                TextLayout { justify: bevy::text::Justify::Right, linebreak: bevy::text::LineBreak::NoWrap }
            })
            Node { min_width: px(0), width: Val::Auto, flex_shrink: 1.0 }
            template(|_| Ok(AccessibleLabel::new("选择工作目录")))
            on(|_: On<Activate>, mut commands: Commands| commands.queue(|world: &mut World| { browse(world); }))--
            Name("ChatClearDirectory") template(|_| Ok(DirectoryControl::Clear))
            @flat_button(JustifyContent::Center, bsn_list! {
                @WidgetryIcon { @path: {BuiltinIcon::WindowClose.path()}, @max_size: {Some(UVec2::splat(16))} }
                Node { width: px(16), height: px(16), flex_shrink: 0.0 }
                template(|_| Ok(Pickable::IGNORE))
            })
            Node { width: px(32), height: px(32), padding: UiRect::ZERO, display: Display::None }
            template(|_| Ok(AccessibleLabel::new("清除工作目录")))
            on(|_: On<Activate>, mut commands: Commands| commands.queue(|world: &mut World| { clear(world); }))--
            Name("ChatFixedDirectory") template(|_| Ok(DirectoryControl::Readout))
            template(|_| Ok(PathLabel)) template(|_| Ok(Pickable::IGNORE))
            Text("")
            TextLayout { justify: bevy::text::Justify::Right, linebreak: bevy::text::LineBreak::NoWrap }
            Node { min_width: px(0), display: Display::None }
        ]
    }
}

fn display(
    chat: Res<Chat>,
    mut readout: Local<(
        Option<agentelier_bridge_connection::SessionId>,
        Option<Color>,
    )>,
    mut labels: Query<(Ref<PathLabel>, &mut Text)>,
    mut controls: Query<(&DirectoryControl, &mut Node, Option<&mut TextColor>)>,
) {
    let id = chat.session().map(|session| session.id);
    if id != readout.0 {
        readout.0 = id;
        if id.is_some() {
            readout.1 = Some(readout_color(readout.1));
        }
    }
    let (directory, read_only) = match chat.state() {
        ChatState::Preparing { directory, .. } => (directory, false),
        ChatState::Open(_) => (
            &chat
                .session()
                .unwrap_or_else(|| panic!("Missing open session"))
                .directory,
            true,
        ),
    };
    for (marker, mut label) in &mut labels {
        if chat.is_changed() || marker.is_added() {
            label.0 = directory
                .as_deref()
                .map_or_else(|| "未设置工作目录".into(), display_path);
        }
    }
    for (control, mut node, color) in &mut controls {
        let visible = match control {
            DirectoryControl::Browse => !read_only,
            DirectoryControl::Clear => !read_only && directory.is_some(),
            DirectoryControl::Readout => read_only,
        };
        if let (DirectoryControl::Readout, true, Some(mut color)) = (control, visible, color) {
            color.set_if_neq(TextColor(
                readout
                    .1
                    .unwrap_or_else(|| panic!("Missing session directory color")),
            ));
        }
        node.reborrow()
            .map_unchanged(|node| &mut node.display)
            .set_if_neq(if visible {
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
    let ChatState::Preparing { directory, .. } = world.resource::<Chat>().state() else {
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
            world
                .resource_mut::<Chat>()
                .set_feedback(format!("无法打开目录选择窗口：{reason}"));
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
    let Some(directory) = chat.draft_directory_mut() else {
        unreachable!("Chat draft changed while choosing its directory");
    };
    match &event.result {
        WidgetryFileDialogResult::Directory(path) => match ProjectStore::check_directory(path) {
            Ok(()) => {
                *directory = Some(path.clone());
                chat.clear_feedback();
            }
            Err(reason) => {
                chat.set_feedback(format!(
                    "无法使用所选目录：{reason}。请重新选择或清除工作目录"
                ));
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
    let Some(directory) = chat.draft_directory_mut() else {
        return false;
    };
    *directory = None;
    chat.clear_feedback();
    true
}

fn close_on_shutdown(host: Res<AgentHost>, picker: Res<DraftPicker>, mut commands: Commands) {
    if host.is_closing()
        && let Some(entity) = picker.0
    {
        WidgetryFileDialog::queue(&mut commands, entity, WidgetryFileDialogAction::Cancel);
    }
}
