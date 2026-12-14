use crate::OpenSettings;
use agentelier_ui_agent_host::AgentHost;
use agentelier_ui_config::{ALLOWED_SCALE_FACTORS, AppConfig, ConfigFile};
use agentelier_ui_model_controls::{ModelControls, ModelSelectionChanged, model_controls};
use agentelier_ui_runtime::window::{
    FIXED_WINDOW_CONTROLS, FinishWindowClosing, WindowClosePhase, fixed_window,
};
use agentelier_ui_theme::secondary_button;
use bevy::{
    prelude::*,
    ui::UiSystems,
    ui_widgets::{Activate, ValueChange},
    window::{CursorSystems, MonitorSelection, WindowCloseRequested, WindowPosition},
};
use bevy_widgetry::{
    combo_box::{WidgetryComboBox, WidgetryComboBoxAppExt, WidgetryComboBoxParts},
    list_view::{
        WidgetryListItemId, WidgetryListModel, WidgetryListViewItem, WidgetryListViewRenderer,
    },
    scene::spawn_scene,
    text::WidgetryText,
    theme::WidgetryTheme,
    ui_scale::WidgetryUiScale,
    window::{
        WidgetryModalWindow, WidgetryWindowBackground, WidgetryWindowTitle, owned_widgetry_window,
        widgetry_window_target,
    },
};
use tracing::{error, info};

#[cfg(feature = "brp")]
mod brp;
mod speaker;
mod switches;

const WINDOW_SIZE: (u32, u32) = (960, 635);
const LABEL_WIDTH: f32 = 165.0;
const CONTENT_PADDING: f32 = 20.0;
const FIELD_GAP: f32 = 10.0;
const FIELD_MIN_HEIGHT: f32 = 65.0;
const CONTROL_ROW_HEIGHT: f32 = 38.0;
const FEEDBACK_GAP: f32 = 6.0;
const SCALE_FIELD_WIDTH: f32 = 150.0;
const SELECTION_MARK_WIDTH: f32 = 2.0;
const SELECTION_MARK_INSET: f32 = 4.0;

#[derive(Resource)]
struct SettingsUi {
    window: Option<Entity>,
    scales: Entity,
}

#[derive(Component)]
pub(super) struct SettingsWindow;

#[derive(Component)]
struct ScaleSelector;

#[derive(Component)]
struct DefaultModelField;

#[derive(Component)]
struct ModelFeedback;

#[derive(Component)]
struct ScaleFeedback;

#[derive(Component)]
struct ScaleSelectionMark(f32);

pub(super) fn install(app: &mut App) {
    app.register_widgetry_combo_box::<f32>()
        .unwrap_or_else(|error| panic!("Could not register the UI scale combo box: {error}"));
    switches::install(app);
    speaker::install(app);
    let mut model = WidgetryListModel::default();
    for scale in ALLOWED_SCALE_FACTORS {
        model
            .push(scale)
            .unwrap_or_else(|error| panic!("Could not add UI scale {scale}: {error}"));
    }
    let scales = app.world_mut().spawn(model).id();
    app.insert_resource(SettingsUi {
        window: None,
        scales,
    })
    .add_observer(open_window)
    .add_observer(forget_window)
    .add_systems(
        Update,
        bind_defaults.after(agentelier_ui_agent_host::AgentHostSystems),
    )
    .add_systems(
        PostUpdate,
        (
            initialize_selection.before(UiSystems::Prepare),
            sync_selection_mark
                .after(UiSystems::Content)
                .before(UiSystems::Layout),
        ),
    )
    .add_systems(
        Last,
        on_native_close
            .after(CursorSystems::Update)
            .before(FinishWindowClosing),
    );
    #[cfg(feature = "brp")]
    brp::install(app);
}

fn open_window(_: On<OpenSettings>, mut commands: Commands) {
    commands.queue(|world: &mut World| {
        open_settings(world);
    });
}

fn open_settings(world: &mut World) -> bool {
    if world.resource::<AgentHost>().is_closing() {
        return false;
    }
    let settings = world.resource::<SettingsUi>();
    if let Some(root) = settings.window {
        return focus_settings(world, root);
    }
    let config = world.resource::<AppConfig>();
    let scene = window(
        settings.scales,
        !config.skip_startup_splash(),
        config.voice_enabled(),
        config.microphone_enabled(),
        config.speaker_filter(),
    );
    let root =
        spawn_scene(world, scene).unwrap_or_else(|error| panic!("Cannot open Settings: {error}"));
    world.resource_mut::<SettingsUi>().window = Some(root);
    true
}

fn focus_settings(world: &mut World, root: Entity) -> bool {
    if world.get::<WindowClosePhase>(root).is_some() {
        return false;
    }
    let Some(mut target) = widgetry_window_target(world, root) else {
        return false;
    };
    let mut modals =
        world.query_filtered::<(Entity, &WidgetryModalWindow), Without<WindowClosePhase>>();
    while let Some(child) = modals.iter(world).find_map(|(root, modal)| {
        (modal.parent == target)
            .then(|| widgetry_window_target(world, root))
            .flatten()
    }) {
        target = child;
    }
    agentelier_ui_runtime::window::focus_existing(world, target);
    true
}

fn window(
    scales: Entity,
    splash_enabled: bool,
    voice_enabled: bool,
    microphone_enabled: bool,
    speaker_filter: bool,
) -> impl Scene {
    bsn! {
        Name("SettingsWindow")
        agentelier_ui_runtime::window::OnDemandWindow
        template(|_| Ok(SettingsWindow))
        @owned_widgetry_window(
            fixed_window(Window {
                title: "设置".into(),
                resolution: WINDOW_SIZE.into(),
                position: WindowPosition::Centered(MonitorSelection::Current),
                ..default()
            }),
            FIXED_WINDOW_CONTROLS,
            WidgetryWindowBackground::Theme,
            Default::default(),
            bsn_list! {
                WidgetryWindowTitle WidgetryText
                Node { margin: UiRect::left(px(CONTENT_PADDING)) }
                template(|_| Ok(Pickable::IGNORE))
            },
            bsn_list! { @settings_content(scales, splash_enabled, voice_enabled, microphone_enabled, speaker_filter) }
        )
    }
}

fn settings_content(
    scales: Entity,
    splash_enabled: bool,
    voice_enabled: bool,
    microphone_enabled: bool,
    speaker_filter: bool,
) -> impl Scene {
    bsn! {
        Node {
            width: percent(100), height: percent(100), padding: UiRect::all(px(CONTENT_PADDING)),
            flex_direction: FlexDirection::Column, row_gap: px(FIELD_GAP),
        }
        Children [
            @settings_field(
                bsn_list! {
                    @row_label("界面缩放")--
                    Name("SettingsScaleSelector")
                    @WidgetryComboBox::<f32> {
                        @source: scales,
                        @renderer: {WidgetryListViewRenderer::new(|scale: &f32| scale_option(*scale))},
                    }
                    template(|_| Ok(ScaleSelector))
                    template(|_| Ok(AccessibleLabel::new("界面缩放")))
                    Node { width: px(SCALE_FIELD_WIDTH) }
                    on(change_scale)
                },
                bsn_list! {
                    Name("SettingsScaleFeedback")
                    template(|_| Ok(ScaleFeedback))
                    Text("") WidgetryText
                    TextLayout { linebreak: bevy::text::LineBreak::WordOrCharacter }
                }
            )--
            @settings_field(
                bsn_list! {
                    @row_label("默认模型与推理设置")--
                    @model_controls("settings", false)
                    template(|_| Ok(DefaultModelField))
                    on(change_defaults)
                },
                bsn_list! {
                    Name("SettingsModelFeedback")
                    template(|_| Ok(ModelFeedback))
                    Node { margin: UiRect::left(px(LABEL_WIDTH)) }
                    Text("") WidgetryText
                    TextLayout { linebreak: bevy::text::LineBreak::WordOrCharacter }
                }
            )--
            @settings_field(
                bsn_list! {
                    @row_label("已归档的聊天")--
                    Name("SettingsManageArchives")
                    @secondary_button(bsn_list! { Text("管理") WidgetryText })
                    template(|_| Ok(AccessibleLabel::new("管理已归档的聊天")))
                    on(|_: On<Activate>, mut commands: Commands| commands.queue(|world: &mut World| { open_archive(world); }))
                },
                ()
            )--
            @switches::row(switches::Setting::Splash, splash_enabled)--
            @switches::row(switches::Setting::Voice, voice_enabled)--
            @switches::row(switches::Setting::Microphone, microphone_enabled)--
            @switches::row_with_controls(switches::Setting::Speaker, speaker_filter, speaker::controls())
        ]
    }
}

fn settings_field(controls: impl SceneList, feedback: impl SceneList) -> impl Scene {
    bsn! {
        Node {
            flex_direction: FlexDirection::Column, min_height: px(FIELD_MIN_HEIGHT),
            row_gap: px(FEEDBACK_GAP), flex_shrink: 0.0,
        }
        Children [
            Node { align_items: AlignItems::Center, min_height: px(CONTROL_ROW_HEIGHT) }
            Children [{controls}]--
            {feedback}
        ]
    }
}

fn scale_option(scale: f32) -> impl SceneList {
    bsn_list! {
        Node {
            position_type: PositionType::Absolute,
            width: px(SELECTION_MARK_WIDTH),
            left: px(SELECTION_MARK_INSET),
            top: px(SELECTION_MARK_INSET), bottom: px(SELECTION_MARK_INSET),
            border_radius: BorderRadius::all(px(SELECTION_MARK_WIDTH)),
        }
        BackgroundColor(Color::NONE)
        template(move |_| Ok(ScaleSelectionMark(scale)))
        template(|_| Ok(Pickable::IGNORE))--
        Text({format!("{:.0}%", scale * 100.0)}) WidgetryText
    }
}

fn row_label(label: &'static str) -> impl Scene {
    bsn! { Text({label}) WidgetryText Node { width: px(LABEL_WIDTH), flex_shrink: 0.0 } }
}

fn bind_defaults(
    defaults: Res<agentelier_ui_agent_host::ModelDefaults>,
    mut fields: Query<&mut ModelControls, With<DefaultModelField>>,
    config: Res<AppConfig>,
    mut feedback: Query<&mut Text, With<ModelFeedback>>,
) {
    for mut field in &mut fields {
        if field.selection != defaults.0 {
            field.selection.clone_from(&defaults.0);
            if config.model_defaults().is_some_and(|saved| {
                defaults
                    .0
                    .as_ref()
                    .is_some_and(|effective| saved != effective)
            }) {
                for mut text in &mut feedback {
                    text.0 = "已保存的默认设置不在当前目录中，新聊天将使用这里显示的组合。".into();
                }
            }
        }
    }
}

fn change_defaults(
    event: On<ModelSelectionChanged>,
    mut defaults: ResMut<agentelier_ui_agent_host::ModelDefaults>,
    file: Res<ConfigFile>,
    mut config: ResMut<AppConfig>,
    mut feedback: Single<&mut Text, With<ModelFeedback>>,
    mut fields: Query<&mut ModelControls, With<DefaultModelField>>,
) {
    match defaults.save(&mut config, &file, &event.selection) {
        Ok(()) => {
            let mut field = fields
                .get_mut(event.entity)
                .unwrap_or_else(|error| panic!("Missing settings model field: {error}"));
            field.selection.clone_from(&defaults.0);
            feedback.0.clear();
        }
        Err(reason) => {
            feedback.0 = format!("无法保存默认模型设置：{reason}");
            error!(%reason, "保存默认模型设置失败");
        }
    }
}

fn sync_selection_mark(
    scale: Res<WidgetryUiScale>,
    theme: Res<WidgetryTheme>,
    rows: Query<(), With<WidgetryListViewItem>>,
    mut marks: Query<(&ScaleSelectionMark, &ChildOf, &mut BackgroundColor)>,
) {
    for (mark, parent, mut background) in &mut marks {
        let color = if mark.0 == scale.get() && rows.contains(parent.parent()) {
            theme.combo_box.list.item.active_border
        } else {
            Color::NONE
        };
        if background.0 != color {
            background.0 = color;
        }
    }
}

fn initialize_selection(
    selectors: Query<Entity, (With<ScaleSelector>, Added<WidgetryComboBoxParts>)>,
    settings: Res<SettingsUi>,
    scale: Res<WidgetryUiScale>,
    models: Query<&WidgetryListModel<f32>>,
    mut commands: Commands,
) {
    for selector in &selectors {
        let model = models
            .get(settings.scales)
            .unwrap_or_else(|error| panic!("UI scale options are missing: {error}"));
        WidgetryComboBox::<f32>::select_id(&mut commands, selector, option_id(model, scale.get()));
    }
}

fn option_id(model: &WidgetryListModel<f32>, scale: f32) -> WidgetryListItemId {
    ALLOWED_SCALE_FACTORS
        .iter()
        .position(|value| *value == scale)
        .and_then(|index| model.id(index))
        .unwrap_or_else(|| panic!("UI scale {scale} is not in the settings options"))
}

fn change_scale(
    event: On<ValueChange<Option<WidgetryListItemId>>>,
    settings: Res<SettingsUi>,
    models: Query<&WidgetryListModel<f32>>,
    file: Res<ConfigFile>,
    mut config: ResMut<AppConfig>,
    mut applied: ResMut<WidgetryUiScale>,
    mut feedback: Single<&mut Text, With<ScaleFeedback>>,
    mut commands: Commands,
) {
    let Some(selected) = event.value else {
        return;
    };
    let model = models
        .get(settings.scales)
        .unwrap_or_else(|error| panic!("UI scale options are missing: {error}"));
    let requested = *model.get_by_id(selected).unwrap_or_else(|| {
        panic!("UI scale selection {selected:?} is not in the settings options")
    });
    let previous = config.scale_factor();
    match apply_scale(&file, &mut config, &mut applied, requested) {
        Ok(true) => {
            feedback.0.clear();
        }
        Ok(false) => {}
        Err(error) => {
            feedback.0 = format!("无法保存界面缩放：{error}");
            WidgetryComboBox::<f32>::select_id(
                &mut commands,
                event.source,
                option_id(model, previous),
            );
            error!(scale_factor = requested, %error, "保存界面缩放失败");
        }
    }
}

fn apply_scale(
    file: &ConfigFile,
    config: &mut AppConfig,
    applied: &mut WidgetryUiScale,
    requested: f32,
) -> std::io::Result<bool> {
    let previous = config.scale_factor();
    if !config.save_scale_factor(file, requested)? {
        return Ok(false);
    }
    applied
        .set(requested)
        .unwrap_or_else(|error| panic!("Saved UI scale {requested} is invalid: {error}"));
    info!(previous, scale_factor = requested, "界面缩放已保存并应用");
    Ok(true)
}

fn on_native_close(
    mut requests: MessageReader<WindowCloseRequested>,
    settings: Res<SettingsUi>,
    mut commands: Commands,
) {
    let Some(root) = settings.window else {
        requests.clear();
        return;
    };
    for request in requests.read() {
        let target = request.window;
        commands.queue(move |world: &mut World| {
            if widgetry_window_target(world, root) == Some(target) {
                request_window_close(world, root);
            }
        });
    }
}

fn open_archive(world: &mut World) -> bool {
    let Some(root) = world.resource::<SettingsUi>().window else {
        return false;
    };
    if world.get::<WindowClosePhase>(root).is_some() {
        return false;
    }
    let Some(parent) = widgetry_window_target(world, root) else {
        return false;
    };
    agentelier_ui_archive_window::open(world, parent)
}

fn request_window_close(world: &mut World, root: Entity) -> bool {
    if world.get::<WindowClosePhase>(root).is_some() {
        return false;
    }
    if let Some(parent) = widgetry_window_target(world, root)
        && world
            .query::<&WidgetryModalWindow>()
            .iter(world)
            .any(|modal| modal.parent == parent)
    {
        return false;
    }
    world.entity_mut(root).insert(WindowClosePhase::Requested);
    true
}

fn forget_window(event: On<Remove<SettingsWindow>>, mut settings: ResMut<SettingsUi>) {
    if settings.window == Some(event.entity) {
        settings.window = None;
    }
}
