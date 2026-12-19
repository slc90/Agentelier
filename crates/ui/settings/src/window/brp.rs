use super::{
    ScaleFeedback, ScaleSelector, SettingsUi, SettingsWindow, VoiceSelector, apply_scale,
    open_settings, option_id, request_window_close, save_voice, switches, voice_label,
};
use agentelier_ui_agent_host::AgentHost;
use agentelier_ui_config::{ALLOWED_SCALE_FACTORS, AppConfig, ConfigFile, VoiceModel};
use agentelier_ui_runtime::brp::{
    BrpEntity, BrpError, BrpRegistrationPlugin, Request, invalid_params, register_method,
    track_named_entities,
};
use bevy::prelude::*;
use bevy_widgetry::{
    combo_box::{WidgetryComboBox, WidgetryComboBoxParts},
    list_view::{WidgetryListModel, WidgetryListViewItem},
    ui_scale::WidgetryUiScale,
    window::widgetry_window_target,
};
use schemars::JsonSchema;
use serde::Deserialize;

const SCOPE: &str = "settings";

pub(super) fn install(app: &mut App) {
    if !app.is_plugin_added::<BrpRegistrationPlugin>() {
        return;
    }
    track_named_entities(
        app,
        SCOPE,
        &[
            ("SettingsWindow", "window.root"),
            ("SettingsManageArchives", "archives.manage"),
            ("SettingsScaleSelector", "scale.selector"),
            ("SettingsScaleFeedback", "scale.feedback"),
            ("SettingsModelFeedback", "model.feedback"),
            ("SettingsSplashToggle", "splash.toggle"),
            ("SettingsSplashFeedback", "splash.feedback"),
            ("SettingsVoiceToggle", "voice.toggle"),
            ("SettingsVoiceModelSelector", "voice.model.selector"),
            ("SettingsSpeakerToggle", "speaker.toggle"),
            ("SettingsSpeakerFeedback", "speaker.feedback"),
            ("SettingsSpeakerEnroll", "speaker.enroll"),
            ("SettingsSpeakerClear", "speaker.clear"),
            ("SettingsVoiceFeedback", "voice.feedback"),
            ("SettingsMicrophoneToggle", "microphone.toggle"),
            ("SettingsMicrophoneFeedback", "microphone.feedback"),
        ],
    );
    app.add_systems(Last, (track_window, track_selectors));
    register_method(
        app,
        "settings_open",
        "Open or reuse Settings without taking focus during background debugging.",
        open,
    );
    register_method(
        app,
        "settings_archive_open",
        "Open the archived chat manager from Settings.",
        |In(params): Request, world: &mut World| {
            params?;
            Ok(super::open_archive(world))
        },
    );
    register_method(
        app,
        "settings_edit_model",
        "Save one model, effort or Fast change to the global defaults.",
        edit_model,
    );
    register_method(
        app,
        "settings_close",
        "Request closing the Settings window. Returns whether a close was requested.",
        close,
    );
    register_method(
        app,
        "settings_get_scale",
        "Read the currently applied UI scale factor.",
        get_scale,
    );
    register_method(
        app,
        "settings_set_scale",
        "Save and apply a UI scale factor of 1.0, 1.25, 1.5 or 2.0. Returns whether it changed.",
        set_scale,
    );
    register_method(
        app,
        "settings_get_splash",
        "Read whether Splash is enabled for the next startup.",
        get_splash,
    );
    register_method(
        app,
        "settings_set_splash",
        "Save whether to play Splash on the next startup. Returns whether it changed.",
        set_switch(switches::Setting::Splash),
    );
    register_method(
        app,
        "settings_get_voice",
        "Read whether assistant voice is enabled for the next startup.",
        |In(params): Request, config: Res<AppConfig>| {
            params?;
            Ok(config.voice_enabled())
        },
    );
    register_method(
        app,
        "settings_set_voice",
        "Save whether to enable assistant voice at the next startup. Returns whether it changed.",
        set_switch(switches::Setting::Voice),
    );
    register_method(
        app,
        "settings_get_voice_model",
        "Read the saved voice model for the next startup, even when voice is disabled.",
        |In(params): Request, config: Res<AppConfig>| {
            params?;
            Ok(voice_label(config.voice_model()))
        },
    );
    register_method(
        app,
        "settings_set_voice_model",
        "Save ZonoMini or Breeze for the next startup. Returns whether the choice changed.",
        set_voice_model,
    );
    register_method(
        app,
        "settings_get_microphone",
        "Read the global microphone preference.",
        |In(params): Request, config: Res<AppConfig>| {
            params?;
            Ok(config.microphone_enabled())
        },
    );
    register_method(
        app,
        "settings_set_microphone",
        "Save and apply the global microphone preference.",
        set_switch(switches::Setting::Microphone),
    );
    register_method(
        app,
        "settings_get_speaker_filter",
        "Read the local speaker filter preference.",
        |In(params): Request, config: Res<AppConfig>| {
            params?;
            Ok(config.speaker_filter())
        },
    );
    register_method(
        app,
        "settings_set_speaker_filter",
        "Enable or disable filtering using the enrolled voice.",
        set_switch(switches::Setting::Speaker),
    );
}

fn track_window(roots: Query<Entity, Added<SettingsWindow>>, mut commands: Commands) {
    for root in &roots {
        commands.queue(move |world: &mut World| {
            if let Some(native) = widgetry_window_target(world, root) {
                world
                    .entity_mut(native)
                    .insert(BrpEntity::new(SCOPE, "window.native"));
            }
        });
    }
}

fn track_selectors(
    settings: Res<SettingsUi>,
    scales: Query<&WidgetryListModel<f32>>,
    voices: Query<&WidgetryListModel<VoiceModel>>,
    selectors: Query<
        (Ref<WidgetryComboBoxParts>, Has<VoiceSelector>),
        Or<(With<ScaleSelector>, With<VoiceSelector>)>,
    >,
    changed_rows: Query<(Entity, &WidgetryListViewItem), Changed<WidgetryListViewItem>>,
    parents: Query<&ChildOf>,
    mut commands: Commands,
) {
    for (parts, voice) in &selectors {
        let prefix = if voice { "voice.model" } else { "scale" };
        if parts.is_changed() {
            for (entity, suffix) in [
                (parts.trigger, "trigger"),
                (parts.popup, "popup"),
                (parts.list, "options"),
            ] {
                commands
                    .entity(entity)
                    .try_insert(BrpEntity::new(SCOPE, format!("{prefix}.{suffix}")));
            }
        }
        for (entity, row) in &changed_rows {
            if !parents
                .iter_ancestors(entity)
                .any(|ancestor| ancestor == parts.list)
            {
                continue;
            }
            let key = if voice {
                let model = voices
                    .get(settings.voices)
                    .unwrap_or_else(|error| panic!("Voice model options are missing: {error}"))
                    .get_by_id(row.id)
                    .unwrap_or_else(|| panic!("Unknown voice model option {:?}", row.id));
                format!("{prefix}.option/{}", voice_label(*model))
            } else {
                let scale = scales
                    .get(settings.scales)
                    .unwrap_or_else(|error| panic!("UI scale options are missing: {error}"))
                    .get_by_id(row.id)
                    .unwrap_or_else(|| panic!("Unknown UI scale option {:?}", row.id));
                format!("{prefix}.option/{:.0}", scale * 100.0)
            };
            commands
                .entity(entity)
                .try_insert(BrpEntity::new(SCOPE, key));
        }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct VoiceModelParams {
    #[schemars(with = "String")]
    model: VoiceModel,
}

fn set_voice_model(
    In(params): Request<VoiceModelParams>,
    host: Res<AgentHost>,
    file: Res<ConfigFile>,
    mut config: ResMut<AppConfig>,
    mut feedback: Query<&mut switches::SwitchFeedback>,
) -> Result<bool, BrpError> {
    let voice = params?.model;
    if host.is_closing() {
        return Ok(false);
    }
    save_voice(&file, &mut config, voice, &mut feedback).map_err(BrpError::internal)
}

fn open(In(params): Request, world: &mut World) -> Result<bool, BrpError> {
    params?;
    Ok(open_settings(world))
}

fn edit_model(
    In(params): Request<agentelier_ui_agent_host::brp::SelectionChange>,
    host: Res<AgentHost>,
    directory: Res<agentelier_ui_agent_host::ModelDirectory>,
    mut defaults: ResMut<agentelier_ui_agent_host::ModelDefaults>,
    file: Res<ConfigFile>,
    mut config: ResMut<AppConfig>,
    mut feedback: Query<&mut Text, With<super::ModelFeedback>>,
) -> Result<bool, BrpError> {
    let change = params?;
    let (agentelier_ui_agent_host::ModelDirectory::Ready(models), Some(current)) =
        (&*directory, defaults.0.as_ref())
    else {
        return Ok(false);
    };
    if host.is_closing() {
        return Ok(false);
    }
    let candidate = current
        .edited(models, change.edit())
        .ok_or_else(|| invalid_params("This model setting is unavailable"))?;
    if candidate == *current {
        return Ok(false);
    }
    let result = defaults.save(&mut config, &file, &candidate);
    for mut text in &mut feedback {
        text.0 = result
            .as_ref()
            .err()
            .map(|error| format!("无法保存默认模型设置：{error}"))
            .unwrap_or_default();
    }
    result.map(|()| true).map_err(BrpError::internal)
}

fn close(In(params): Request, world: &mut World) -> Result<bool, BrpError> {
    params?;
    let root = world.resource::<SettingsUi>().window;
    Ok(root.is_some_and(|root| request_window_close(world, root)))
}

fn get_scale(In(params): Request, applied: Res<WidgetryUiScale>) -> Result<f32, BrpError> {
    params?;
    Ok(applied.get())
}

fn get_splash(In(params): Request, config: Res<AppConfig>) -> Result<bool, BrpError> {
    params?;
    Ok(!config.skip_startup_splash())
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SwitchParams {
    enabled: bool,
}

fn set_switch(
    setting: switches::Setting,
) -> impl Fn(
    Request<SwitchParams>,
    Res<AgentHost>,
    Res<ConfigFile>,
    ResMut<AppConfig>,
    Query<&mut switches::SwitchFeedback>,
) -> Result<bool, BrpError>
+ Clone {
    move |In(params): Request<SwitchParams>,
          host: Res<AgentHost>,
          file: Res<ConfigFile>,
          mut config: ResMut<AppConfig>,
          mut feedback: Query<&mut switches::SwitchFeedback>| {
        let enabled = params?.enabled;
        if host.is_closing() {
            return Ok(false);
        }
        switches::save(setting, &file, &mut config, enabled, &mut feedback)
            .map_err(BrpError::internal)
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ScaleParams {
    scale_factor: f32,
}

fn set_scale(
    In(params): Request<ScaleParams>,
    host: Res<AgentHost>,
    file: Res<ConfigFile>,
    mut config: ResMut<AppConfig>,
    mut applied: ResMut<WidgetryUiScale>,
    settings: Res<SettingsUi>,
    models: Query<&WidgetryListModel<f32>>,
    selectors: Query<Entity, (With<ScaleSelector>, With<WidgetryComboBoxParts>)>,
    mut feedback: Query<&mut Text, With<ScaleFeedback>>,
    mut commands: Commands,
) -> Result<bool, BrpError> {
    let requested = params?.scale_factor;
    if !ALLOWED_SCALE_FACTORS.contains(&requested) {
        return Err(invalid_params("scale_factor must be 1.0, 1.25, 1.5 or 2.0"));
    }
    if host.is_closing() {
        return Ok(false);
    }
    let changed =
        apply_scale(&file, &mut config, &mut applied, requested).map_err(BrpError::internal)?;
    if changed && let Ok(selector) = selectors.single() {
        let model = models
            .get(settings.scales)
            .unwrap_or_else(|error| panic!("UI scale options are missing: {error}"));
        WidgetryComboBox::<f32>::select_id(&mut commands, selector, option_id(model, requested));
        for mut text in &mut feedback {
            text.0.clear();
        }
    }
    Ok(changed)
}
