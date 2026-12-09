use crate::{artifacts::MediaBlock, transcript};
use agentelier_bridge_connection::{
    ArtifactId, ArtifactMedia, AudioFormat, ImageFormat, SessionId,
};
use agentelier_ui_chat_session::{Chat, Records};
use agentelier_ui_runtime::window::fixed_window;
use agentelier_ui_shell::{
    flat_button::{flat_button_colors, flat_button_scene, label},
    menu,
};
use bevy::{
    picking::{
        events::{PointerClick, PointerPress},
        pointer::PointerButton,
    },
    prelude::*,
    tasks::{IoTaskPool, Task, futures::check_ready},
    ui::{ComputedUiTargetCamera, UiTargetCamera},
    ui_widgets::Activate,
    window::{MonitorSelection, PrimaryWindow, RequestRedraw, WindowPosition},
};
use bevy_widgetry::{
    file_dialog::{
        WidgetryFileDialog, WidgetryFileDialogFilter, WidgetryFileDialogFilterId,
        WidgetryFileDialogModality, WidgetryFileDialogMode, WidgetryFileDialogPlugin,
        WidgetryFileDialogResult, WidgetryFileDialogResultEvent, WidgetryFileDialogWindow,
    },
    scene::WidgetrySceneCommandsExt,
};
use std::sync::Arc;

const MENU_LAYER: i32 = 20;
const SAVE_MENU_HOVER: Color = Color::srgb_u8(0x56, 0x6A, 0x58);
pub(super) const DIALOG_NAME: &str = "ChatArtifactSaveDialog";

#[derive(Clone, Copy, Component)]
struct SaveMenu(Entity);

#[derive(Clone, Copy, Component)]
struct SaveDialog {
    source: Entity,
    session: SessionId,
    artifact: ArtifactId,
}

#[derive(Component)]
struct ExportWork {
    dialog: SaveDialog,
    task: Task<std::io::Result<()>>,
}

#[derive(Component)]
struct ExportStatus;

pub(super) fn status() -> impl Scene {
    bsn! {
        Name("ChatArtifactExportStatus") Text::default() @transcript::message_ink()
        template(|_| Ok(ExportStatus))
        Node { display: Display::None, max_width: percent(100) }
    }
}

pub(super) fn interaction() -> impl Scene {
    bsn! { on(context_menu) }
}

pub(super) fn install(app: &mut App) {
    if !app.is_plugin_added::<WidgetryFileDialogPlugin>() {
        app.add_plugins(WidgetryFileDialogPlugin);
    }
    app.add_observer(confirmed).add_systems(
        Update,
        (dismiss_stale, finish).after(transcript::show_progress),
    );
}

fn context_menu(
    mut event: On<PointerClick>,
    parents: Query<&ChildOf>,
    media: Query<(&MediaBlock, &ComputedUiTargetCamera)>,
    primary: Query<&Window, With<PrimaryWindow>>,
    menus: Query<Entity, With<SaveMenu>>,
    mut commands: Commands,
) {
    if event.button != PointerButton::Secondary {
        return;
    }
    let Some((entity, block, camera)) = std::iter::once(event.entity)
        .chain(parents.iter_ancestors(event.entity))
        .find_map(|entity| {
            media
                .get(entity)
                .ok()
                .map(|(block, camera)| (entity, block, camera))
        })
    else {
        return;
    };
    if block.0.is_none() {
        return;
    }
    let Some(camera) = camera.get() else {
        return;
    };
    event.propagate(false);
    let window = primary
        .single()
        .unwrap_or_else(|error| panic!("Missing main window for the media menu: {error}"));
    for menu in &menus {
        commands.entity(menu).despawn();
    }
    let origin = event.pointer.position.clamp(
        Vec2::ZERO,
        Vec2::new(
            window.width() - menu::WIDTH,
            window.height() - menu::SINGLE_ITEM_HEIGHT,
        )
        .max(Vec2::ZERO),
    );
    commands.spawn_scene_with_error_handler(menu(entity, camera, origin));
}

fn menu(source: Entity, camera: Entity, origin: Vec2) -> impl Scene {
    let mut colors = flat_button_colors();
    colors.hovered.background = Some(SAVE_MENU_HOVER);
    bsn! {
        Name("ChatArtifactSaveMenuLayer") GlobalZIndex(MENU_LAYER)
        template(move |_| Ok(SaveMenu(source)))
        UiTargetCamera(camera)
        Node { position_type: PositionType::Absolute, left: px(0), top: px(0), width: percent(100), height: percent(100) }
        Children [
            Node { position_type: PositionType::Absolute, left: px(0), top: px(0), width: percent(100), height: percent(100) }
            on(dismiss)--
            Name("ChatArtifactSaveMenu")
            @menu::panel(bsn_list! {
                Name("ChatSaveArtifact")
                @flat_button_scene(JustifyContent::Start, bsn_list! { @label("另存为") }, colors)
                Node { height: px(menu::ITEM_HEIGHT), min_height: px(menu::ITEM_HEIGHT),
                    padding: UiRect::horizontal(px(menu::ITEM_INSET)), border: UiRect::ZERO }
                on(activate)
            })
            Node { left: px(origin.x), top: px(origin.y) }
        ]
    }
}

fn dismiss(event: On<PointerPress>, parents: Query<&ChildOf>, mut commands: Commands) {
    let layer = parents
        .get(event.entity)
        .unwrap_or_else(|error| panic!("Missing media menu overlay: {error}"))
        .parent();
    commands.entity(layer).despawn();
}

fn dismiss_stale(
    menus: Query<(Entity, &SaveMenu)>,
    media: Query<(), With<MediaBlock>>,
    keys: Res<ButtonInput<KeyCode>>,
    mut commands: Commands,
) {
    for (entity, menu) in &menus {
        if keys.just_pressed(KeyCode::Escape) || !media.contains(menu.0) {
            commands.entity(entity).despawn();
        }
    }
}

fn activate(
    event: On<Activate>,
    parents: Query<&ChildOf>,
    menus: Query<&SaveMenu>,
    mut commands: Commands,
) {
    let (layer, source) = parents
        .iter_ancestors(event.entity)
        .find_map(|entity| menus.get(entity).ok().map(|menu| (entity, menu.0)))
        .unwrap_or_else(|| panic!("Save item has no media menu"));
    commands.entity(layer).despawn();
    commands.queue(move |world: &mut World| {
        open_dialog(world, source);
    });
}

pub(super) fn open_dialog(world: &mut World, source: Entity) -> bool {
    if world.query::<&SaveDialog>().iter(world).next().is_some()
        || world
            .query::<&ExportWork>()
            .iter(world)
            .any(|work| work.dialog.source == source)
    {
        return false;
    }
    let Some(artifact) = world
        .get::<MediaBlock>(source)
        .and_then(|block| block.0.as_ref())
    else {
        return false;
    };
    let title = match artifact.media {
        ArtifactMedia::Image { .. } => "图片另存为",
        ArtifactMedia::Audio { .. } => "音频另存为",
    };
    let extension = extension(artifact.media);
    let dialog = SaveDialog {
        source,
        session: artifact.origin.session,
        artifact: artifact.id,
    };
    let primary = world
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .single(world)
        .unwrap_or_else(|error| panic!("Missing main window for artifact export: {error}"));
    let directory = world
        .resource::<Chat>()
        .session()
        .and_then(|session| session.directory.clone());
    let fallback = match std::env::current_dir() {
        Ok(path) => path,
        Err(error) => {
            let mut status_query = world.query_filtered::<(Entity, &ChildOf), With<ExportStatus>>();
            if let Some((entity, _)) = status_query
                .iter(world)
                .find(|(_, parent)| parent.parent() == source)
            {
                let mut entity = world.entity_mut(entity);
                entity
                    .get_mut::<Text>()
                    .unwrap_or_else(|| panic!("Export status has no label"))
                    .0 = format!("无法打开保存窗口：{error}");
                entity
                    .get_mut::<Node>()
                    .unwrap_or_else(|| panic!("Export status has no layout"))
                    .display = Display::Flex;
            }
            tracing::error!(artifact = %dialog.artifact, %error, "无法打开产物保存窗口");
            return false;
        }
    };
    let filter = WidgetryFileDialogFilter {
        id: WidgetryFileDialogFilterId(extension.to_owned()),
        label: extension.to_ascii_uppercase(),
        suffixes: vec![extension.to_owned()],
        default_extension: Some(extension.to_owned()),
    };
    world.commands().spawn_scene_with_error_handler(bsn! {
        Name(DIALOG_NAME)
        template(move |_| Ok(dialog))
        @WidgetryFileDialog {
            @mode: WidgetryFileDialogMode::SaveFile,
            @filters: {vec![filter]},
            @allow_different_extension: true,
            @initial_directory: {directory},
            @fallback_directory: {Some(fallback)},
            @storage_scope: {Some("chat-artifact-export".to_owned())},
            @window: {Some(WidgetryFileDialogWindow {
                native: fixed_window(Window { title: title.into(), position: WindowPosition::Centered(MonitorSelection::Current), ..WidgetryFileDialogWindow::default().native }),
                parent: Some(primary), modality: WidgetryFileDialogModality::Modal,
            })},
        }
    });
    true
}

fn extension(media: ArtifactMedia) -> &'static str {
    match media {
        ArtifactMedia::Image { format } => match format {
            ImageFormat::Jpeg => "jpg",
            ImageFormat::Png => "png",
            ImageFormat::Webp => "webp",
            ImageFormat::Gif => "gif",
            ImageFormat::Bmp => "bmp",
        },
        ArtifactMedia::Audio { format, .. } => match format {
            AudioFormat::Wav => "wav",
            AudioFormat::Mp3 => "mp3",
            AudioFormat::Flac => "flac",
        },
    }
}

fn confirmed(
    event: On<WidgetryFileDialogResultEvent>,
    dialogs: Query<&SaveDialog>,
    media: Query<&Children, With<MediaBlock>>,
    mut statuses: Query<(&mut Text, &mut Node), With<ExportStatus>>,
    records: Res<Records>,
    mut commands: Commands,
) {
    let Ok(&dialog) = dialogs.get(event.entity) else {
        return;
    };
    let path = match &event.result {
        WidgetryFileDialogResult::SavePath(path) => path.clone(),
        WidgetryFileDialogResult::Cancelled => return,
        _ => panic!("Artifact save dialog returned a non-save result"),
    };
    set_status(dialog.source, None, &media, &mut statuses);
    let store = Arc::clone(records.sessions());
    let task = IoTaskPool::get()
        .spawn(async move { store.export_artifact(dialog.session, dialog.artifact, &path) });
    commands.spawn(ExportWork { dialog, task });
    tracing::info!(session = %dialog.session, artifact = %dialog.artifact, "已发起会话产物另存");
}

fn finish(
    mut work: Query<(Entity, &mut ExportWork)>,
    media: Query<&Children, With<MediaBlock>>,
    mut statuses: Query<(&mut Text, &mut Node), With<ExportStatus>>,
    mut redraw: MessageWriter<RequestRedraw>,
    mut commands: Commands,
) {
    for (entity, mut work) in &mut work {
        redraw.write(RequestRedraw);
        let Some(result) = check_ready(&mut work.task) else {
            continue;
        };
        let dialog = work.dialog;
        match result {
            Ok(()) => {
                tracing::info!(session = %dialog.session, artifact = %dialog.artifact, "已另存会话产物原件")
            }
            Err(error) => {
                tracing::error!(session = %dialog.session, artifact = %dialog.artifact, %error, "会话产物另存失败");
                set_status(
                    dialog.source,
                    Some(format!("另存失败：{error}")),
                    &media,
                    &mut statuses,
                );
            }
        }
        commands.entity(entity).despawn();
    }
}

fn set_status(
    source: Entity,
    error: Option<String>,
    media: &Query<&Children, With<MediaBlock>>,
    statuses: &mut Query<(&mut Text, &mut Node), With<ExportStatus>>,
) {
    if let Ok(children) = media.get(source) {
        for child in children.iter() {
            if let Ok((mut label, mut node)) = statuses.get_mut(child) {
                node.display = if error.is_some() {
                    Display::Flex
                } else {
                    Display::None
                };
                label.0 = error.unwrap_or_default();
                return;
            }
        }
        panic!("Media block has no export feedback label");
    }
}
