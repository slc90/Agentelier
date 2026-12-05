use agentelier_ui_agent_host::{AgentHost, AgentHostSystems};
use agentelier_ui_config::{AppConfig, AvatarSettings, ConfigFile};
use agentelier_ui_runtime::window::{FinishWindowClosing, WindowClosePhase, fixed_window, modal};
use agentelier_ui_theme::secondary_button;
use bevy::{
    asset::AssetPath,
    diagnostic::FrameCount,
    prelude::*,
    render::renderer::RenderDevice,
    ui::{InteractionDisabled, UiSystems, widget::NodeImageMode},
    ui_widgets::Activate,
    window::{
        CursorSystems, MonitorSelection, PrimaryWindow, WindowCloseRequested, WindowPosition,
    },
};
use bevy_widgetry::{
    button::WidgetryButton,
    file_dialog::{
        WidgetryFileDialog, WidgetryFileDialogAction, WidgetryFileDialogModality,
        WidgetryFileDialogMode, WidgetryFileDialogResult, WidgetryFileDialogResultEvent,
        WidgetryFileDialogWindow,
    },
    icon::{WidgetryIcon, WidgetryIconColorOverrides, WidgetryIconStateColorOverrides},
    job::{JobId, JobManager, JobOptions, JobOutcome, JobRead, JobReceiver, SendStatus},
    scene::WidgetrySceneCommandsExt,
    text::WidgetryText,
    window::widgetry_window_target,
};
use editor::{Crop, Picture, Selection};
use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
};
use storage::{Loaded, Original, StagedOriginal};
use tracing::{error, info, warn};

#[cfg(feature = "brp")]
mod brp;
mod editor;
mod storage;

const DATA_SPACE: &str = "gpt_space";
const USER_DIRECTORY: &str = "user";
const READING: &str = "正在读取头像图片…";
const SAVING: &str = "正在保存头像…";

#[derive(Resource)]
struct AvatarDirectory(PathBuf);

#[derive(Resource)]
pub struct DefaultUserAvatar(AssetPath<'static>);

#[derive(Resource, Default, Clone, Copy, PartialEq, Eq)]
pub enum AvatarAccess {
    #[default]
    Unavailable,
    View,
    Edit,
}

#[derive(Resource)]
struct AccessProvider(fn(&World) -> AvatarAccess);

pub fn avatar_access_from(app: &mut App, access: fn(&World) -> AvatarAccess) {
    app.insert_resource(AccessProvider(access));
}

pub struct AvatarPlugin {
    directory: PathBuf,
    default_image: AssetPath<'static>,
}

impl AvatarPlugin {
    pub fn new(executable: &Path, default_image: AssetPath<'static>) -> Self {
        Self {
            directory: executable.with_file_name(DATA_SPACE).join(USER_DIRECTORY),
            default_image,
        }
    }
}

#[derive(Resource, Default)]
struct AvatarUi {
    applied: Option<Applied>,
    popup: Option<Popup>,
    restore: Option<(AvatarSettings, Job<Loaded>)>,
}

struct Applied {
    picture: Picture,
    crop: Crop,
}

struct Popup {
    root: Entity,
    stage: Stage,
}

enum Stage {
    Ready(Option<String>),
    Picking(Entity),
    Reading(Job<Loaded>),
    Editing(Edit),
}

struct Edit {
    root: Entity,
    original: Original,
    status: SaveStatus,
}

enum SaveStatus {
    Ready(Option<String>),
    Saving(Job<StagedOriginal>),
}

impl AvatarUi {
    fn is_editable(&self) -> bool {
        matches!(
            self.popup.as_ref().map(|popup| &popup.stage),
            Some(Stage::Editing(Edit {
                status: SaveStatus::Ready(_),
                ..
            }))
        )
    }
}

#[derive(Clone, Copy)]
enum Face {
    Account,
    Popup,
}

#[derive(Component)]
struct DefaultFace(Face);

#[derive(Component)]
struct CustomFace(Face);

#[derive(Component, Clone, Copy)]
enum Feedback {
    Popup,
    Editor,
}

#[derive(Component, Clone, Copy)]
enum Control {
    Choose,
    Edit,
}

impl Plugin for AvatarPlugin {
    fn build(&self, app: &mut App) {
        editor::install(app);
        app.insert_resource(AvatarDirectory(self.directory.clone()))
            .insert_resource(DefaultUserAvatar(self.default_image.clone()))
            .init_resource::<AvatarAccess>()
            .init_resource::<AvatarUi>()
            .add_systems(Startup, restore)
            .add_systems(Update, receive.after(AgentHostSystems))
            .add_systems(
                PostUpdate,
                (refresh_access, sync_faces, sync_status)
                    .chain()
                    .before(UiSystems::Content),
            )
            .add_systems(
                Last,
                close_requested
                    .after(CursorSystems::Update)
                    .before(FinishWindowClosing),
            )
            .add_observer(picture_selected);
        #[cfg(feature = "brp")]
        brp::install(app);
    }
}

fn refresh_access(world: &mut World) {
    let access = current_access(world);
    world.resource_mut::<AvatarAccess>().set_if_neq(access);
}

fn current_access(world: &World) -> AvatarAccess {
    (world.resource::<AccessProvider>().0)(world)
}

pub fn title_avatar(path: AssetPath<'static>, size: u32) -> impl Scene {
    face(Face::Account, size, "TitleAvatarImage", path)
}

impl DefaultUserAvatar {
    pub fn message_avatar(&self, size: u32) -> impl Scene + use<> {
        face(Face::Account, size, "ChatUserAvatarImage", self.0.clone())
    }
}

fn face(
    audience: Face,
    size: u32,
    image_name: &'static str,
    path: AssetPath<'static>,
) -> impl Scene {
    bsn! {
        @editor::circle(size as f32)
        Node { align_items: AlignItems::Center, justify_content: JustifyContent::Center }
        template(|_| Ok(Pickable::IGNORE))
        Children [
            @WidgetryIcon {
                @path: {path.clone()},
                @max_size: {Some(UVec2::splat(size))},
                @colors: {WidgetryIconColorOverrides {
                    normal: WidgetryIconStateColorOverrides {foreground: Some(Color::WHITE)},
                    ..default()
                }},
            }
            template(move |_| Ok(DefaultFace(audience)))
            template(|_| Ok(Pickable::IGNORE))--
            Name(image_name)
            @editor::circle(size as f32)
            Node { position_type: PositionType::Absolute }
            ImageNode { image_mode: NodeImageMode::Stretch }
            Visibility::Hidden
            template(move |_| Ok(CustomFace(audience)))
            template(|_| Ok(Pickable::IGNORE))
        ]
    }
}

fn popup(parent: Entity, path: AssetPath<'static>) -> impl Scene {
    const FACE_SIZE: u32 = 72;
    bsn! {
        Name("AvatarPopup")
        @modal(parent, "用户头像", (340, 240), bsn_list! {
            Node {
                width: percent(100), flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center, row_gap: px(12), padding: UiRect::all(px(16)),
            }
            Children [
                @face(Face::Popup, FACE_SIZE, "PopupAvatarImage", path)--
                Name("AvatarChoose") @secondary_button(bsn_list! {
                    Text("选择图片") WidgetryText template(|_| Ok(Pickable::IGNORE))
                })
                Node { min_height: px(34), padding: UiRect::horizontal(px(14)), align_items: AlignItems::Center }
                template(|_| Ok(Control::Choose)) on(choose_pressed)--
                @feedback("AvatarPopupFeedback", Feedback::Popup)
            ]
        })
    }
}

fn button(name: &'static str, label: &'static str) -> impl Scene {
    bsn! {
        Name(name)
        @WidgetryButton {
            @children: {Some(Box::new(bsn_list! {
                Text(label) WidgetryText template(|_| Ok(Pickable::IGNORE))
            }) as Box<dyn SceneList>)},
        }
        Node { min_height: px(34), padding: UiRect::horizontal(px(14)), align_items: AlignItems::Center }
    }
}

fn feedback(name: &'static str, feedback: Feedback) -> impl Scene {
    bsn! {
        Name(name)
        Text::default() WidgetryText
        TextLayout::linebreak(bevy::text::LineBreak::AnyCharacter)
        Node { min_height: px(22), width: percent(100) }
        template(move |_| Ok(feedback))
    }
}

fn available(world: &World) -> bool {
    current_access(world) == AvatarAccess::Edit
}

pub fn open_popup(world: &mut World) -> bool {
    if !available(world) || world.resource::<AvatarUi>().popup.is_some() {
        return false;
    }
    let parent = world
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .single(world)
        .unwrap_or_else(|_| panic!("Avatar popup requires the primary window"));
    let path = world.resource::<DefaultUserAvatar>().0.clone();
    let root = world
        .commands()
        .spawn_scene_with_error_handler(popup(parent, path))
        .id();
    world.resource_mut::<AvatarUi>().popup = Some(Popup {
        root,
        stage: Stage::Ready(None),
    });
    true
}

fn choose_pressed(_: On<Activate>, mut commands: Commands) {
    commands.queue(|world: &mut World| {
        choose(world);
    });
}

fn choose(world: &mut World) -> bool {
    if !available(world) {
        return false;
    }
    let Some(Popup {
        root,
        stage: Stage::Ready(_),
    }) = &world.resource::<AvatarUi>().popup
    else {
        return false;
    };
    let parent = native(world, *root);
    let fallback = match std::env::current_dir() {
        Ok(directory) => directory,
        Err(reason) => {
            popup_mut(world).stage = Stage::Ready(Some(format!("无法打开图片选择窗口：{reason}")));
            error!(%reason, "无法取得图片选择窗口的起始目录");
            return false;
        }
    };
    let picker = world
        .commands()
        .spawn_scene_with_error_handler(bsn! {
            Name("AvatarPicker")
            @WidgetryFileDialog {
                @mode: {WidgetryFileDialogMode::PickFile},
                @initial_directory: {Some(fallback.clone())},
                @fallback_directory: {Some(fallback)},
                @storage_scope: {Some("user-avatar".to_owned())},
                @window: {Some(WidgetryFileDialogWindow {
                    native: fixed_window(Window {
                        title: "选择头像图片".into(),
                        position: WindowPosition::Centered(MonitorSelection::Current),
                        ..WidgetryFileDialogWindow::default().native
                    }),
                    parent: Some(parent),
                    modality: WidgetryFileDialogModality::Modal,
                })},
            }
        })
        .id();
    popup_mut(world).stage = Stage::Picking(picker);
    true
}

fn picture_selected(event: On<WidgetryFileDialogResultEvent>, mut commands: Commands) {
    let picker = event.entity;
    let result = event.result.clone();
    commands.queue(move |world: &mut World| {
        if !matches!(&world.resource::<AvatarUi>().popup, Some(Popup { stage: Stage::Picking(root), .. }) if *root == picker) {
            return;
        }
        popup_mut(world).stage = Stage::Ready(None);
        if !available(world) {
            return;
        }
        let path = match result {
            WidgetryFileDialogResult::File(path) => path,
            WidgetryFileDialogResult::Cancelled => {
                info!("已取消选择头像图片");
                return;
            }
            _ => panic!("Avatar picker returned a non-file result"),
        };
        let limit = texture_limit(world);
        popup_mut(world).stage = match Job::start(world, "读取头像图片", move || Loaded::read(&path, limit)) {
            Ok(job) => Stage::Reading(job),
            Err(reason) => Stage::Ready(Some(reason)),
        };
    });
}

fn save(world: &mut World) -> bool {
    if !available(world) || !world.resource::<AvatarUi>().is_editable() {
        return false;
    }
    let original = edit_mut(world).original.clone();
    let directory = world.resource::<AvatarDirectory>().0.clone();
    edit_mut(world).status = match Job::start(world, "保存头像原图", move || {
        original.stage(&directory)
    }) {
        Ok(job) => SaveStatus::Saving(job),
        Err(reason) => SaveStatus::Ready(Some(reason)),
    };
    true
}

fn cancel_edit(world: &mut World) -> bool {
    if !world.resource::<AvatarUi>().is_editable() {
        return false;
    }
    close_editor(world);
    info!("已取消编辑头像");
    true
}

fn close_editor(world: &mut World) {
    let root = edit_mut(world).root;
    popup_mut(world).stage = Stage::Ready(None);
    world.entity_mut(root).insert(WindowClosePhase::Requested);
}

fn close_requested(mut requests: MessageReader<WindowCloseRequested>, mut commands: Commands) {
    for request in requests.read() {
        let window = request.window;
        commands.queue(move |world: &mut World| {
            let Some(popup) = &world.resource::<AvatarUi>().popup else {
                return;
            };
            let root = popup.root;
            match &popup.stage {
                Stage::Editing(edit)
                    if widgetry_window_target(world, edit.root) == Some(window) =>
                {
                    cancel_edit(world);
                }
                Stage::Ready(_) if widgetry_window_target(world, root) == Some(window) => {
                    world.resource_mut::<AvatarUi>().popup = None;
                    world.entity_mut(root).insert(WindowClosePhase::Requested);
                }
                _ => {}
            }
        });
    }
}

fn native(world: &World, root: Entity) -> Entity {
    widgetry_window_target(world, root)
        .unwrap_or_else(|| panic!("Avatar window {root} lost its native target"))
}

fn popup_mut(world: &mut World) -> &mut Popup {
    world
        .resource_mut::<AvatarUi>()
        .into_inner()
        .popup
        .as_mut()
        .unwrap_or_else(|| panic!("Avatar operation lost its popup"))
}

fn edit_mut(world: &mut World) -> &mut Edit {
    match &mut popup_mut(world).stage {
        Stage::Editing(edit) => edit,
        _ => panic!("Avatar operation lost its editor"),
    }
}

fn texture_limit(world: &World) -> u32 {
    world
        .resource::<RenderDevice>()
        .limits()
        .max_texture_dimension_2d
}

fn restore(world: &mut World) {
    let Some(settings) = world.resource::<AppConfig>().user_avatar() else {
        return;
    };
    let directory = world.resource::<AvatarDirectory>().0.clone();
    let limit = texture_limit(world);
    if let Ok(job) = Job::start(world, "恢复用户头像", move || {
        Loaded::restore(&directory, settings.original, limit)
    }) {
        world.resource_mut::<AvatarUi>().restore = Some((settings, job));
    }
}

fn receive(world: &mut World) {
    let frame = world.resource::<FrameCount>().0;
    let manager = world.resource::<JobManager>().clone();
    let closing = world.resource::<AgentHost>().is_closing();
    world.resource_scope(|world, mut ui: Mut<AvatarUi>| {
        if let Some((settings, job)) = &mut ui.restore
            && let Some(result) = job.poll(&manager, frame)
        {
            let settings = *settings;
            ui.restore = None;
            if !closing && world.resource::<AppConfig>().user_avatar() == Some(settings) {
                match result {
                    Ok(loaded) => {
                        let (picture, _) = add_picture(world, loaded);
                        let crop = Crop::restored(settings.center, settings.zoom, picture.pixels);
                        ui.applied = Some(Applied { picture, crop });
                    }
                    Err(reason) => warn!(%reason, "无法恢复已保存的用户头像，显示默认头像"),
                }
            }
        }
        let Some(popup) = &mut ui.popup else {
            return;
        };
        match &mut popup.stage {
            Stage::Picking(picker) if closing => {
                WidgetryFileDialog::queue(
                    &mut world.commands(),
                    *picker,
                    WidgetryFileDialogAction::Cancel,
                );
            }
            Stage::Reading(job) => {
                if let Some(result) = job.poll(&manager, frame) {
                    popup.stage = match result {
                        Ok(loaded) if !closing => {
                            let parent = native(world, popup.root);
                            let (picture, original) = add_picture(world, loaded);
                            let root = world
                                .commands()
                                .spawn_scene_with_error_handler(editor::scene(parent, picture))
                                .id();
                            info!("已读取头像图片");
                            Stage::Editing(Edit {
                                root,
                                original,
                                status: SaveStatus::Ready(None),
                            })
                        }
                        Ok(_) => Stage::Ready(None),
                        Err(reason) => {
                            error!(%reason, "无法读取所选头像图片");
                            Stage::Ready(Some(reason))
                        }
                    };
                }
            }
            Stage::Editing(Edit {
                root,
                status: SaveStatus::Saving(job),
                ..
            }) => {
                if let Some(result) = job.poll(&manager, frame) {
                    if closing {
                        popup.stage = Stage::Ready(None);
                        return;
                    }
                    match result.and_then(|original| commit(world, original)) {
                        Ok(applied) => {
                            world.entity_mut(*root).insert(WindowClosePhase::Requested);
                            popup.stage = Stage::Ready(None);
                            ui.applied = Some(applied);
                            info!("已保存用户头像");
                        }
                        Err(reason) => {
                            let Stage::Editing(edit) = &mut popup.stage else {
                                unreachable!()
                            };
                            error!(%reason, "无法保存用户头像");
                            edit.status = SaveStatus::Ready(Some(reason));
                        }
                    }
                }
            }
            _ => {}
        }
    });
}

fn add_picture(world: &mut World, loaded: Loaded) -> (Picture, Original) {
    let texture_pixels = loaded.image.size();
    let handle = world.resource_mut::<Assets<Image>>().add(loaded.image);
    (
        Picture {
            handle,
            pixels: loaded.pixels,
            texture_pixels,
        },
        loaded.original,
    )
}

fn commit(world: &mut World, original: StagedOriginal) -> Result<Applied, String> {
    let Selection { picture, crop, .. } = world
        .query::<&Selection>()
        .single(world)
        .unwrap_or_else(|_| panic!("Saving avatar lost its selection"))
        .clone();
    let directory = world.resource::<AvatarDirectory>();
    let file = original
        .publish(&directory.0)
        .map_err(|reason| format!("无法保存头像原图：{reason}"))?;
    let previous = world.resource::<AppConfig>().user_avatar();
    let settings = AvatarSettings {
        original: file,
        center: crop.center.to_array(),
        zoom: crop.zoom,
    };
    let result = world.resource_scope(|world, mut config: Mut<AppConfig>| {
        config.save_user_avatar(world.resource::<ConfigFile>(), settings)
    });
    let directory = &world.resource::<AvatarDirectory>().0;
    if let Err(reason) = result {
        storage::discard(file, directory);
        return Err(format!("无法保存头像配置：{reason}"));
    }
    if let Some(previous) = previous {
        storage::discard(previous.original, directory);
    }
    Ok(Applied { picture, crop })
}

fn sync_faces(
    ui: Res<AvatarUi>,
    access: Res<AvatarAccess>,
    mut defaults: Query<(&DefaultFace, &mut Visibility), Without<CustomFace>>,
    mut images: Query<(&CustomFace, &mut Visibility, &mut ImageNode)>,
) {
    let applied = |face| match face {
        Face::Account if *access == AvatarAccess::Unavailable => None,
        _ => ui.applied.as_ref(),
    };
    for (face, mut visibility) in &mut defaults {
        visibility.set_if_neq(if applied(face.0).is_some() {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        });
    }
    for (face, mut visibility, mut image) in &mut images {
        if let Some(applied) = applied(face.0) {
            applied.picture.update_image(&mut image, applied.crop);
            visibility.set_if_neq(Visibility::Inherited);
        } else {
            visibility.set_if_neq(Visibility::Hidden);
        }
    }
}

fn sync_status(
    ui: Res<AvatarUi>,
    mut labels: Query<(&Feedback, &mut Text)>,
    controls: Query<(Entity, &Control, Has<InteractionDisabled>)>,
    mut commands: Commands,
) {
    let Some(popup) = &ui.popup else {
        return;
    };
    for (target, mut label) in &mut labels {
        let message = match (target, &popup.stage) {
            (Feedback::Popup, Stage::Ready(error)) => error.as_deref(),
            (Feedback::Popup, Stage::Reading(_)) => Some(READING),
            (
                Feedback::Editor,
                Stage::Editing(Edit {
                    status: SaveStatus::Ready(error),
                    ..
                }),
            ) => error.as_deref(),
            (
                Feedback::Editor,
                Stage::Editing(Edit {
                    status: SaveStatus::Saving(_),
                    ..
                }),
            ) => Some(SAVING),
            _ => None,
        }
        .unwrap_or_default();
        if label.0 != message {
            label.0 = message.to_owned();
        }
    }
    for (entity, control, disabled) in &controls {
        let enabled = match control {
            Control::Choose => matches!(popup.stage, Stage::Ready(_)),
            Control::Edit => ui.is_editable(),
        };
        if enabled && disabled {
            commands.entity(entity).remove::<InteractionDisabled>();
        } else if !enabled && !disabled {
            commands.entity(entity).insert(InteractionDisabled);
        }
    }
}

struct Job<T> {
    id: JobId,
    receiver: JobReceiver<io::Result<T>>,
    result: Option<Arc<io::Result<T>>>,
    started: u32,
}

impl<T: Send + Sync + 'static> Job<T> {
    fn start(
        world: &World,
        label: &'static str,
        work: impl FnOnce() -> io::Result<T> + Send + 'static,
    ) -> Result<Self, String> {
        let options = JobOptions {
            label: Some(label.into()),
            ..default()
        };
        let (id, receiver) = world
            .resource::<JobManager>()
            .spawn_thread(options, move |context| {
                if context.is_cancelled() || context.send_blocking(work())? == SendStatus::Canceled
                {
                    context.acknowledge_cancel();
                }
                Ok(())
            })
            .map_err(|reason| {
                error!(%reason, operation = label, "无法启动头像文件操作");
                format!("无法启动{label}：{reason}")
            })?;
        info!(?id, operation = label, "已开始头像文件操作");
        Ok(Self {
            id,
            receiver,
            result: None,
            started: world.resource::<FrameCount>().0,
        })
    }

    fn poll(&mut self, manager: &JobManager, frame: u32) -> Option<Result<T, String>> {
        if frame == self.started {
            return None;
        }
        loop {
            match self.receiver.try_recv().unwrap_or_else(|reason| {
                panic!("Avatar job result could not be received: {reason}")
            }) {
                JobRead::Item(item) => {
                    assert!(
                        self.result.replace(item).is_none(),
                        "Avatar job returned multiple results"
                    );
                }
                JobRead::Finished(outcome) => {
                    manager.remove(self.id).unwrap_or_else(|reason| {
                        panic!("Could not remove finished avatar job: {reason}")
                    });
                    return Some(match outcome {
                        JobOutcome::Completed => self
                            .result
                            .take()
                            .and_then(Arc::into_inner)
                            .unwrap_or_else(|| panic!("Avatar job did not deliver its result"))
                            .map_err(|reason| reason.to_string()),
                        JobOutcome::Canceled => Err("头像操作已取消".into()),
                        JobOutcome::Failed(reason) => Err(reason.to_string()),
                    });
                }
                JobRead::Empty => return None,
                JobRead::Closed => panic!("Avatar job receiver closed before completion"),
            }
        }
    }
}
