use super::{LABEL_WIDTH, row_label, settings_field};
use agentelier_ui_agent_host::{AgentHost, OpenAiApiSaveError};
use agentelier_ui_config::{AppConfig, ConfigFile};
use agentelier_ui_theme::{FOCUS, secondary_button_color_overrides};
use bevy::{
    input_focus::{InputFocus, tab_navigation::TabIndex},
    prelude::*,
    ui::{Checked, UiSystems},
};
use bevy_widgetry::{
    button::WidgetryButtonStateColorOverrides,
    text::WidgetryText,
    theme::WidgetryTheme,
    toggle_button::{
        WidgetryToggleButton, WidgetryToggleButtonChanged, WidgetryToggleButtonColorOverrides,
        WidgetryToggleButtonHeadless, WidgetryToggleButtonPlugin,
        WidgetryToggleButtonStateColorOverrides,
    },
};
use tracing::{error, info};

const SWITCH_WIDTH: f32 = 46.0;
const SWITCH_HEIGHT: f32 = 26.0;
const SWITCH_PADDING: f32 = 3.0;
const THUMB_SIZE: f32 = 18.0;

#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub(super) enum SettingSwitch {
    Splash,
    OpenAiApi,
}

impl SettingSwitch {
    fn enabled(self, config: &AppConfig) -> bool {
        match self {
            Self::Splash => !config.skip_startup_splash(),
            Self::OpenAiApi => config.openai_api_enabled(),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Splash => "Splash",
            Self::OpenAiApi => "使用 OpenAI API",
        }
    }

    fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::Splash => ("SettingsSplashToggle", "SettingsSplashFeedback"),
            Self::OpenAiApi => ("SettingsOpenAiApiToggle", "SettingsOpenAiApiFeedback"),
        }
    }
}

#[derive(Component)]
pub(super) struct SwitchFeedback(SettingSwitch);

pub(super) fn install(app: &mut App) {
    if !app.is_plugin_added::<WidgetryToggleButtonPlugin>() {
        app.add_plugins(WidgetryToggleButtonPlugin);
    }
    app.add_systems(
        PostUpdate,
        (sync_switch, sync_api_feedback).before(UiSystems::Prepare),
    );
}

pub(super) fn row(setting: SettingSwitch, enabled: bool) -> impl Scene {
    let label = setting.label();
    let (toggle_name, feedback_name) = setting.names();
    let secondary = secondary_button_color_overrides();
    let state =
        |style: WidgetryButtonStateColorOverrides| WidgetryToggleButtonStateColorOverrides {
            background: style.background,
            border: style.border,
            foreground: style.foreground,
        };
    let colors = WidgetryToggleButtonColorOverrides {
        normal: state(secondary.normal),
        hovered: state(secondary.hovered),
        pressed: state(secondary.pressed),
        disabled: state(secondary.disabled),
        ..default()
    };
    settings_field(
        bsn_list! {
            @row_label(label)--
            Name({toggle_name})
            @WidgetryToggleButton { @selected: enabled, @colors: colors }
            template(move |_| Ok(setting))
            template(move |_| Ok(AccessibleLabel::new(label)))
            template(|_| Ok(Outline::new(px(2), px(2), Color::NONE)))
            TabIndex(0)
            Node {
                width: px(SWITCH_WIDTH), height: px(SWITCH_HEIGHT), min_height: px(SWITCH_HEIGHT),
                padding: UiRect::all(px(SWITCH_PADDING)), flex_shrink: 0.0,
                border_radius: BorderRadius::all(px(SWITCH_HEIGHT * 0.5)),
            }
            on(changed)
            Children [
                Node {
                    width: px(THUMB_SIZE), height: px(THUMB_SIZE), flex_shrink: 0.0,
                    border_radius: BorderRadius::all(px(THUMB_SIZE * 0.5)),
                }
                BackgroundColor Pickable::IGNORE
            ]
        },
        bsn_list! {
            Name({feedback_name})
            template(move |_| Ok(SwitchFeedback(setting)))
            Node { margin: UiRect::left(px(LABEL_WIDTH)) }
            Text("") WidgetryText
            TextLayout { linebreak: bevy::text::LineBreak::WordOrCharacter }
        },
    )
}

fn sync_switch(
    config: Res<AppConfig>,
    theme: Res<WidgetryTheme>,
    focus: Res<InputFocus>,
    mut switches: Query<(
        Entity,
        &SettingSwitch,
        Has<Checked>,
        &mut Node,
        &mut Outline,
        &Children,
    )>,
    mut thumbs: Query<&mut BackgroundColor>,
    mut commands: Commands,
) {
    for (entity, setting, checked, mut node, mut outline, children) in &mut switches {
        let enabled = setting.enabled(&config);
        if checked != enabled {
            WidgetryToggleButtonHeadless::set_selected(&mut commands, entity, enabled);
        }
        node.reborrow()
            .map_unchanged(|node| &mut node.justify_content)
            .set_if_neq(if enabled {
                JustifyContent::FlexEnd
            } else {
                JustifyContent::FlexStart
            });
        outline
            .reborrow()
            .map_unchanged(|outline| &mut outline.color)
            .set_if_neq(if focus.get() == Some(entity) {
                FOCUS
            } else {
                Color::NONE
            });
        let mut thumb = thumbs
            .get_mut(children[0])
            .unwrap_or_else(|error| panic!("Missing settings switch thumb: {error}"));
        thumb.set_if_neq(BackgroundColor(if enabled {
            theme.check_box.checked.normal.mark
        } else {
            theme.check_box.unchecked.normal.foreground
        }));
    }
}

fn changed(
    event: On<WidgetryToggleButtonChanged>,
    host: Res<AgentHost>,
    settings: Query<&SettingSwitch>,
    file: Res<ConfigFile>,
    mut config: ResMut<AppConfig>,
    mut api_feedback: ResMut<OpenAiApiSaveError>,
    mut feedback: Query<(&SwitchFeedback, &mut Text)>,
) {
    let setting = *settings
        .get(event.entity)
        .unwrap_or_else(|error| panic!("Missing setting switch: {error}"));
    if !host.is_closing() && event.selected != setting.enabled(&config) {
        match setting {
            SettingSwitch::Splash => {
                drop(save_splash_enabled(
                    &file,
                    &mut config,
                    event.selected,
                    &mut feedback,
                ));
            }
            SettingSwitch::OpenAiApi => {
                drop(host.save_openai_api_enabled(
                    &mut config,
                    &file,
                    &mut api_feedback,
                    event.selected,
                ));
            }
        }
    }
}

fn sync_api_feedback(
    error: Res<OpenAiApiSaveError>,
    mut feedback: Query<(&SwitchFeedback, &mut Text)>,
) {
    let reason = error.0.as_deref().unwrap_or_default();
    for (field, mut text) in &mut feedback {
        if field.0 == SettingSwitch::OpenAiApi && text.0 != reason {
            text.0 = reason.to_owned();
        }
    }
}

pub(super) fn save_splash_enabled(
    file: &ConfigFile,
    config: &mut AppConfig,
    enabled: bool,
    feedback: &mut Query<(&SwitchFeedback, &mut Text)>,
) -> std::io::Result<bool> {
    let result = config.save_skip_startup_splash(file, !enabled);
    let label = SettingSwitch::Splash.label();
    match &result {
        Ok(changed) => info!(label, enabled, changed, "已处理开关设置"),
        Err(error) => error!(label, enabled, %error, "保存开关设置失败"),
    }
    for (field, mut text) in feedback {
        if field.0 == SettingSwitch::Splash {
            text.0 = result
                .as_ref()
                .err()
                .map(|error| format!("无法保存 {label} 设置：{error}"))
                .unwrap_or_default();
        }
    }
    result
}
