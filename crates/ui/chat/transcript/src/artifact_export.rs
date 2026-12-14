use crate::{artifacts::MediaBlock, transcript};
use agentelier_bridge_connection::{
    ArtifactId, ArtifactMedia, AudioFormat, ImageFormat, SessionId, SessionImage,
};
use agentelier_ui_chat_images::{self as images, ImageEntry};
use agentelier_ui_chat_session::{Chat, Records};
use agentelier_ui_runtime::window::fixed_window;
use agentelier_ui_shell::{
    flat_button::{flat_button, label},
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
use clipboard::{clipboard_path, copy_file, copy_image};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, BufReader},
    sync::Arc,
};

mod clipboard;

const MENU_LAYER: i32 = 20;
pub(super) const DIALOG_NAME: &str = "ChatArtifactSaveDialog";

#[derive(Clone, Copy, Component)]
pub(super) struct SaveMenu(Entity);

#[derive(Clone, Component)]
struct SaveDialog {
    source: Entity,
    session: SessionId,
    target: SaveTarget,
}

#[derive(Clone)]
enum SaveTarget {
    Artifact(ArtifactId),
    Attachment(SessionImage),
}

type SourceFilter = Or<(With<MediaBlock>, With<ImageEntry>)>;

#[derive(Component)]
struct ExportWork {
    source: Entity,
    session: SessionId,
    action: ExportAction,
    task: Task<std::io::Result<()>>,
}

enum ExportAction {
    Copy,
    Save,
}

#[derive(Component)]
struct ExportStatus;

pub(super) fn status() -> impl Scene {
    bsn! {
        Name("ChatArtifactExportStatus") Text::default() @agentelier_markdown::message_ink()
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

pub(super) fn context_menu(
    mut event: On<PointerClick>,
    parents: Query<&ChildOf>,
    media: Query<
        (
            &ComputedUiTargetCamera,
            Option<&MediaBlock>,
            Option<&ImageEntry>,
        ),
        SourceFilter,
    >,
    primary: Query<&Window, With<PrimaryWindow>>,
    menus: Query<Entity, With<SaveMenu>>,
    mut commands: Commands,
) {
    if event.button != PointerButton::Secondary {
        return;
    }
    let Some((entity, (camera, block, image))) = std::iter::once(event.entity)
        .chain(parents.iter_ancestors(event.entity))
        .find_map(|entity| media.get(entity).ok().map(|source| (entity, source)))
    else {
        return;
    };
    if image.is_none() && block.is_none_or(|block| block.0.is_none()) {
        return;
    }
    let editable = image.is_some_and(images::can_edit);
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
            window.height()
                - menu::SINGLE_ITEM_HEIGHT
                - menu::ITEM_HEIGHT
                - if editable { menu::ITEM_HEIGHT } else { 0.0 },
        )
        .max(Vec2::ZERO),
    );
    commands.spawn_scene_with_error_handler(menu(entity, camera, origin, editable));
}

fn menu(source: Entity, camera: Entity, origin: Vec2, editable: bool) -> impl Scene {
    let edit_item = editable.then_some(bsn! {
        Name("ChatEditArtifact")
        @flat_button(JustifyContent::Start, bsn_list! { @label("编辑图片") })
        Node { height: px(menu::ITEM_HEIGHT), min_height: px(menu::ITEM_HEIGHT),
            padding: UiRect::horizontal(px(menu::ITEM_INSET)), border: UiRect::ZERO }
        on(activate_edit)
    });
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
                @{edit_item}--
                Name("ChatCopyArtifact")
                @flat_button(JustifyContent::Start, bsn_list! { @label("复制") })
                Node { height: px(menu::ITEM_HEIGHT), min_height: px(menu::ITEM_HEIGHT),
                    padding: UiRect::horizontal(px(menu::ITEM_INSET)), border: UiRect::ZERO }
                on(activate_copy)--
                Name("ChatSaveArtifact")
                @flat_button(JustifyContent::Start, bsn_list! { @label("另存为") })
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
    media: Query<(), SourceFilter>,
    keys: Res<ButtonInput<KeyCode>>,
    mut commands: Commands,
) {
    for (entity, menu) in &menus {
        if keys.just_pressed(KeyCode::Escape) || !media.contains(menu.0) {
            commands.entity(entity).despawn();
        }
    }
}

fn activate_edit(
    event: On<Activate>,
    parents: Query<&ChildOf>,
    menus: Query<&SaveMenu>,
    mut commands: Commands,
) {
    let (layer, source) = menu_source(event.entity, &parents, &menus);
    commands.entity(layer).despawn();
    commands.queue(move |world: &mut World| {
        images::open_editor(world, source);
    });
}

fn menu_source(
    entity: Entity,
    parents: &Query<&ChildOf>,
    menus: &Query<&SaveMenu>,
) -> (Entity, Entity) {
    parents
        .iter_ancestors(entity)
        .find_map(|entity| menus.get(entity).ok().map(|menu| (entity, menu.0)))
        .unwrap_or_else(|| panic!("Image menu item has no source"))
}

fn activate_copy(
    event: On<Activate>,
    parents: Query<&ChildOf>,
    menus: Query<&SaveMenu>,
    mut commands: Commands,
) {
    let (layer, source) = menu_source(event.entity, &parents, &menus);
    commands.entity(layer).despawn();
    commands.queue(move |world: &mut World| {
        copy_media(world, source);
    });
}

fn activate(
    event: On<Activate>,
    parents: Query<&ChildOf>,
    menus: Query<&SaveMenu>,
    mut commands: Commands,
) {
    let (layer, source) = menu_source(event.entity, &parents, &menus);
    commands.entity(layer).despawn();
    commands.queue(move |world: &mut World| {
        open_dialog(world, source);
    });
}

pub(super) fn copy_media(world: &mut World, source: Entity) -> bool {
    if world
        .query::<&ExportWork>()
        .iter(world)
        .any(|work| matches!(work.action, ExportAction::Copy))
    {
        return false;
    }
    let store = Arc::clone(world.resource::<Records>().sessions());
    let (session, task) = if let Some(entry) = world.get::<ImageEntry>(source) {
        let image = entry.source.clone();
        let format = entry.format;
        let animated = entry.animated;
        (
            image.session,
            IoTaskPool::get().spawn(async move {
                if animated {
                    let mut key = DefaultHasher::new();
                    image.hash(&mut key);
                    let path = clipboard_path(key.finish(), format.extensions_str()[0]);
                    image.export(&store, &path)?;
                    return copy_file(path);
                }
                let original = BufReader::new(image.open(&store)?);
                let pixels = images::decode_static(original, format)
                    .map_err(io::Error::other)?
                    .into_rgba8();
                copy_image(pixels)
            }),
        )
    } else if let Some(artifact) = world
        .get::<MediaBlock>(source)
        .and_then(|block| block.0.as_ref())
    {
        let session = artifact.origin.session;
        let id = artifact.id;
        let media = artifact.media;
        (
            session,
            IoTaskPool::get().spawn(async move {
                if matches!(media, ArtifactMedia::Image { .. }) {
                    return Err(io::Error::other("图片尚未加载成功，请在显示后重试。"));
                }
                let path = clipboard_path(id, extension(media));
                store.export_artifact(session, id, &path)?;
                copy_file(path)
            }),
        )
    } else {
        return false;
    };
    tracing::info!(%session, "已发起会话媒体复制");
    world.spawn(ExportWork {
        source,
        session,
        action: ExportAction::Copy,
        task,
    });
    true
}

pub(super) fn open_dialog(world: &mut World, source: Entity) -> bool {
    if world.query::<&SaveDialog>().iter(world).next().is_some()
        || world
            .query::<&ExportWork>()
            .iter(world)
            .any(|work| work.source == source)
    {
        return false;
    }
    let artifact = world
        .get::<MediaBlock>(source)
        .and_then(|block| block.0.as_ref());
    let image = world.get::<ImageEntry>(source);
    let (session, title, extension, target) = if let Some(artifact) = artifact {
        let title = match artifact.media {
            ArtifactMedia::Image { .. } => "图片另存为",
            ArtifactMedia::Audio { .. } => "音频另存为",
        };
        (
            artifact.origin.session,
            title,
            extension(artifact.media),
            SaveTarget::Artifact(artifact.id),
        )
    } else if let Some(image) = image {
        (
            image.source.session,
            "图片另存为",
            image.format.extensions_str()[0],
            SaveTarget::Attachment(image.source.clone()),
        )
    } else {
        return false;
    };
    let dialog = SaveDialog {
        source,
        session,
        target,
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
            tracing::error!(%error, "无法打开产物保存窗口");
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
        template(move |_| Ok(dialog.clone()))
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
    media: Query<&Children, SourceFilter>,
    mut statuses: Query<(&mut Text, &mut Node), With<ExportStatus>>,
    records: Res<Records>,
    mut commands: Commands,
) {
    let Ok(dialog) = dialogs.get(event.entity) else {
        return;
    };
    let path = match &event.result {
        WidgetryFileDialogResult::SavePath(path) => path.clone(),
        WidgetryFileDialogResult::Cancelled => return,
        _ => panic!("Artifact save dialog returned a non-save result"),
    };
    set_status(dialog.source, None, &media, &mut statuses);
    let store = Arc::clone(records.sessions());
    let target = dialog.target.clone();
    let session = dialog.session;
    let task = IoTaskPool::get().spawn(async move {
        match target {
            SaveTarget::Artifact(id) => store.export_artifact(session, id, &path),
            SaveTarget::Attachment(image) => image.export(&store, &path),
        }
    });
    commands.spawn(ExportWork {
        source: dialog.source,
        session,
        action: ExportAction::Save,
        task,
    });
    tracing::info!(%session, "已发起会话原件另存");
}

fn finish(
    mut work: Query<(Entity, &mut ExportWork)>,
    media: Query<&Children, SourceFilter>,
    mut statuses: Query<(&mut Text, &mut Node), With<ExportStatus>>,
    mut redraw: MessageWriter<RequestRedraw>,
    mut commands: Commands,
) {
    for (entity, mut work) in &mut work {
        redraw.write(RequestRedraw);
        let Some(result) = check_ready(&mut work.task) else {
            continue;
        };
        let action = match work.action {
            ExportAction::Save => "另存",
            ExportAction::Copy => "复制",
        };
        match result {
            Ok(()) => {
                set_status(work.source, None, &media, &mut statuses);
                tracing::info!(session = %work.session, "会话媒体{action}成功")
            }
            Err(error) => {
                tracing::error!(session = %work.session, %error, "会话媒体{action}失败");
                set_status(
                    work.source,
                    Some(format!("{action}失败：{error}")),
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
    media: &Query<&Children, SourceFilter>,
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
