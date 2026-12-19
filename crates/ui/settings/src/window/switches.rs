use super::{LABEL_WIDTH, row_label, settings_field};
use agentelier_ui_agent_host::{AgentHost, MicrophoneStatus};
use agentelier_ui_config::{AppConfig, ConfigFile};
use agentelier_ui_theme::{
    CONTROL, DIVIDER, FOCUS, HOVER, MUTED, PRESSED, SELECTED, Wash, surface,
};
use bevy::{
    input_focus::{IsFocused, IsFocusedHelper, tab_navigation::TabIndex},
    picking::{cursor::EntityCursor, hover::Hovered},
    prelude::*,
    ui::{Checked, Pressed, UiSystems, Val2},
    window::{RequestRedraw, SystemCursorIcon},
};
use bevy_widgetry::{
    icon::{WidgetryIcon, WidgetryIconColorOverrides, WidgetryIconStateColorOverrides},
    text::WidgetryText,
    toggle_button::{
        WidgetryToggleButtonChanged, WidgetryToggleButtonHeadless, WidgetryToggleButtonPlugin,
    },
};
use tracing::{error, info};

const SWITCH_WIDTH: f32 = 56.0;
const SWITCH_HEIGHT: f32 = 30.0;
const THUMB_SIZE: f32 = 22.0;
const GLYPH_SIZE: u32 = 16;
const TRAVEL: f32 = SWITCH_WIDTH - SWITCH_HEIGHT;
const SLIDE_SECONDS: f32 = 0.16;

#[derive(Component, FromTemplate)]
struct Rail {
    thumb: Entity,
    position: f32,
}

#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub(super) enum Setting {
    Splash,
    Voice,
    Microphone,
    Speaker,
}

impl Setting {
    fn label(self) -> &'static str {
        match self {
            Self::Splash => "Splash",
            Self::Voice => "助手语音",
            Self::Microphone => "麦克风",
            Self::Speaker => "只听本人",
        }
    }

    fn enabled(self, config: &AppConfig) -> bool {
        match self {
            Self::Splash => !config.skip_startup_splash(),
            Self::Voice => config.voice_enabled(),
            Self::Microphone => config.microphone_enabled(),
            Self::Speaker => config.speaker_filter(),
        }
    }
}

#[derive(Component)]
pub(super) struct SwitchFeedback {
    pub(super) setting: Setting,
    pub(super) error: Option<String>,
}

pub(super) fn install(app: &mut App) {
    if !app.is_plugin_added::<WidgetryToggleButtonPlugin>() {
        app.add_plugins(WidgetryToggleButtonPlugin);
    }
    app.add_systems(
        PostUpdate,
        (sync_switch, sync_feedback).before(UiSystems::Prepare),
    );
}

fn sync_feedback(
    enrollment: Res<agentelier_ui_agent_host::SpeakerEnrollment>,
    config: Res<AppConfig>,
    status: Res<MicrophoneStatus>,
    mut labels: Query<(&SwitchFeedback, &mut Text)>,
) {
    for (feedback, mut text) in &mut labels {
        let label = feedback.error.as_deref().unwrap_or_else(|| {
            if feedback.setting == Setting::Microphone && config.microphone_enabled() {
                status.label()
            } else if feedback.setting == Setting::Voice {
                "助手语音开关和语音模型在重启后生效。"
            } else if feedback.setting == Setting::Speaker {
                if !enrollment.feedback.is_empty() {
                    &enrollment.feedback
                } else if config.speaker_profile().is_some() {
                    "已保存在本机。关闭过滤会保留声纹。"
                } else {
                    "请在安静环境下录入三句话，完成后自动开启过滤。"
                }
            } else {
                ""
            }
        });
        if text.0 != label {
            text.0 = label.to_owned();
        }
    }
}

pub(super) fn row(setting: Setting, enabled: bool) -> impl Scene {
    row_with_controls(setting, enabled, ())
}

pub(super) fn row_with_controls(
    setting: Setting,
    enabled: bool,
    extra: impl SceneList + 'static,
) -> impl Scene {
    let label = setting.label();
    let (toggle, feedback) = match setting {
        Setting::Splash => ("SettingsSplashToggle", "SettingsSplashFeedback"),
        Setting::Voice => ("SettingsVoiceToggle", "SettingsVoiceFeedback"),
        Setting::Microphone => ("SettingsMicrophoneToggle", "SettingsMicrophoneFeedback"),
        Setting::Speaker => ("SettingsSpeakerToggle", "SettingsSpeakerFeedback"),
    };
    let path = match setting {
        Setting::Splash => agentelier_ui_assets::splash_switch_icon(),
        Setting::Voice => agentelier_ui_assets::voice_switch_icon(),
        Setting::Microphone | Setting::Speaker => agentelier_ui_assets::microphone_switch_icon(),
    };
    let colors = WidgetryIconColorOverrides {
        normal: WidgetryIconStateColorOverrides {
            foreground: Some(CONTROL),
        },
        ..default()
    };
    let initial: f32 = if enabled { 1.0 } else { 0.0 };
    settings_field(
        bsn_list! {
            @row_label(label)--
            Name({toggle})
            @WidgetryToggleButtonHeadless { @selected: enabled }
            Rail { thumb: #Knob, position: {initial} }
            @surface(Wash::Glaze) BackgroundColor BorderColor
            template(|_| Ok(EntityCursor::System(SystemCursorIcon::Pointer)))
            template(move |_| Ok(setting))
            template(move |_| Ok(AccessibleLabel::new(label)))
            template(|_| Ok(Outline::new(px(2), px(2), Color::NONE)))
            TabIndex(0)
            Node {
                width: px(SWITCH_WIDTH), height: px(SWITCH_HEIGHT), min_height: px(SWITCH_HEIGHT),
                border: UiRect::all(px(1)), padding: UiRect::all(px(3)), align_items: AlignItems::Center, flex_shrink: 0.0,
                border_radius: BorderRadius::all(px(SWITCH_HEIGHT * 0.5)),
            }
            on(changed)
            Children [
                #Knob Node {
                    justify_content: JustifyContent::Center, align_items: AlignItems::Center,
                    width: px(THUMB_SIZE), height: px(THUMB_SIZE), flex_shrink: 0.0,
                    border_radius: BorderRadius::all(px(THUMB_SIZE * 0.5)),
                }
                BackgroundColor Pickable::IGNORE
                Children [
                    @WidgetryIcon { @path: path, @max_size: {Some(UVec2::splat(GLYPH_SIZE))}, @colors: colors }
                    Node { width: px(GLYPH_SIZE as f32), height: px(GLYPH_SIZE as f32) }
                    Pickable::IGNORE
                ]
            ]--
            {extra}
        },
        bsn_list! {
            Name({feedback})
            template(move |_| Ok(SwitchFeedback { setting, error: None }))
            Node { margin: UiRect::left(px(LABEL_WIDTH)) }
            Text("") WidgetryText
            TextLayout { linebreak: bevy::text::LineBreak::WordOrCharacter }
        },
    )
}

fn sync_switch(
    config: Res<AppConfig>,
    focus: IsFocusedHelper,
    time: Res<Time>,
    mut switches: Query<(
        Entity,
        &Setting,
        Has<Checked>,
        &Hovered,
        Has<Pressed>,
        &mut Rail,
        &mut BackgroundColor,
        &mut BorderColor,
        &mut Outline,
    )>,
    mut thumbs: Query<(&mut BackgroundColor, &mut UiTransform), Without<Rail>>,
    mut redraw: MessageWriter<RequestRedraw>,
    mut commands: Commands,
) {
    for (entity, setting, checked, hover, pressed, mut rail, mut track, mut rim, mut outline) in
        &mut switches
    {
        let enabled = setting.enabled(&config);
        if checked != enabled {
            WidgetryToggleButtonHeadless::set_selected(&mut commands, entity, enabled);
        }
        let accent = match setting {
            Setting::Splash => FOCUS,
            Setting::Voice | Setting::Microphone | Setting::Speaker => {
                Color::srgb_u8(145, 225, 207)
            }
        };
        track.set_if_neq(BackgroundColor(if pressed {
            PRESSED
        } else if enabled {
            SELECTED
        } else if hover.0 {
            HOVER
        } else {
            CONTROL
        }));
        rim.set_if_neq(BorderColor::all(if enabled || hover.0 {
            accent
        } else {
            DIVIDER
        }));
        outline
            .reborrow()
            .map_unchanged(|outline| &mut outline.color)
            .set_if_neq(if focus.is_focus_visible(entity) {
                FOCUS
            } else {
                Color::NONE
            });
        let (mut fill, mut transform) = thumbs
            .get_mut(rail.thumb)
            .unwrap_or_else(|error| panic!("Missing settings switch thumb: {error}"));
        fill.set_if_neq(BackgroundColor(if enabled { accent } else { MUTED }));
        let target = if enabled { 1.0 } else { 0.0 };
        if rail.position != target {
            let step = time.delta_secs() / SLIDE_SECONDS;
            rail.position += (target - rail.position).clamp(-step, step);
            redraw.write(RequestRedraw);
        }
        let t = rail.position;
        transform.set_if_neq(UiTransform {
            translation: Val2::px(TRAVEL * t * t * (3.0 - 2.0 * t), 0.0),
            scale: Vec2::splat(if pressed {
                0.88
            } else if hover.0 {
                1.08
            } else {
                1.0
            }),
            ..default()
        });
    }
}

fn changed(
    event: On<WidgetryToggleButtonChanged>,
    host: Res<AgentHost>,
    file: Res<ConfigFile>,
    mut config: ResMut<AppConfig>,
    settings: Query<&Setting>,
    mut feedback: Query<&mut SwitchFeedback>,
) {
    let setting = *settings
        .get(event.entity)
        .unwrap_or_else(|error| panic!("Missing switch setting: {error}"));
    if !host.is_closing() && event.selected != setting.enabled(&config) {
        drop(save(
            setting,
            &file,
            &mut config,
            event.selected,
            &mut feedback,
        ));
    }
}

pub(super) fn save(
    setting: Setting,
    file: &ConfigFile,
    config: &mut AppConfig,
    enabled: bool,
    feedback: &mut Query<&mut SwitchFeedback>,
) -> std::io::Result<bool> {
    let result = match setting {
        Setting::Splash => config.save_skip_startup_splash(file, !enabled),
        Setting::Voice => config.save_voice_enabled(file, enabled),
        Setting::Microphone => config.save_microphone_enabled(file, enabled),
        Setting::Speaker => config.save_speaker_filter(file, enabled),
    };
    let label = setting.label();
    match &result {
        Ok(changed) => info!(label, enabled, changed, "已处理开关设置"),
        Err(error) => error!(label, enabled, %error, "保存开关设置失败"),
    }
    for mut target in feedback {
        if target.setting == setting {
            target.error = result
                .as_ref()
                .err()
                .map(|error| format!("无法保存 {label} 设置：{error}"));
        }
    }
    result
}
