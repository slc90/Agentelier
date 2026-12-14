use crate::AppShutdownRequested;
use agentelier_ui_config::{AppConfig, ConfigFile};
use bevy::{prelude::*, text::LineBreak, window::PrimaryWindow};
use bevy_widgetry::{
    message_box::{
        WidgetryMessageBoxButtons, WidgetryMessageBoxPlugin, WidgetryMessageBoxResult,
        WidgetryMessageBoxResultEvent, widgetry_message_box,
    },
    scene::spawn_scene,
    text::WidgetryText,
};
use tracing::{error, info};

#[derive(Component)]
pub(crate) struct VoiceError;

pub(crate) fn install(app: &mut App) {
    if !app.is_plugin_added::<WidgetryMessageBoxPlugin>() {
        app.add_plugins(WidgetryMessageBoxPlugin);
    }
    #[cfg(feature = "brp")]
    register(app);
}

pub(crate) fn show(world: &mut World, reason: String) {
    world.write_message(AppShutdownRequested::VoiceFailure);
    let message = format!("Agentelier 将退出。是否在下次启动时关闭助手语音？\n\n{reason}");
    dialog(world, message, WidgetryMessageBoxButtons::YesNo);
}

fn dialog(world: &mut World, message: String, buttons: WidgetryMessageBoxButtons) {
    let parent = world
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .single(world)
        .unwrap_or_else(|error| panic!("Missing primary window for voice error: {error}"));
    let scene = bsn! {
        Name("VoiceError") template(|_| Ok(VoiceError))
        @widgetry_message_box(
            parent, "助手语音服务错误", buttons, Default::default(), bsn_list! {
                Name("VoiceErrorReason")
                Text(message) WidgetryText TextLayout { linebreak: LineBreak::WordOrCharacter }
            }
        )
        on(resolve)
    };
    spawn_scene(world, scene).unwrap_or_else(|error| panic!("Cannot display voice error: {error}"));
}

fn resolve(
    event: On<WidgetryMessageBoxResultEvent>,
    mut config: ResMut<AppConfig>,
    file: Res<ConfigFile>,
    mut commands: Commands,
) {
    if event.result == WidgetryMessageBoxResult::Yes {
        match config.save_voice_enabled(&file, false) {
            Ok(changed) => info!(changed, "已处理关闭助手语音的请求"),
            Err(error) => {
                error!(%error, "无法保存助手语音设置");
                commands.queue(move |world: &mut World| {
                    dialog(
                        world,
                        format!("无法保存助手语音设置：{error}"),
                        WidgetryMessageBoxButtons::Ok,
                    );
                });
            }
        }
    }
}

#[cfg(feature = "brp")]
fn register(app: &mut App) {
    use agentelier_ui_runtime::brp::{
        BrpEntity, BrpRegistrationPlugin, Request, register_method, track_named_entities,
    };
    use bevy_widgetry::{message_box::WidgetryMessageBox, window::widgetry_window_target};

    if !app.is_plugin_added::<BrpRegistrationPlugin>() {
        return;
    }
    const SCOPE: &str = "voice.error";
    track_named_entities(
        app,
        SCOPE,
        &[
            ("VoiceError", "window.root"),
            ("VoiceErrorReason", "reason"),
        ],
    );
    app.add_systems(
        Last,
        |dialogs: Query<Entity, Added<VoiceError>>, mut commands: Commands| {
            for dialog in &dialogs {
                commands.queue(move |world: &mut World| {
                    if let Some(window) = widgetry_window_target(world, dialog) {
                        world
                            .entity_mut(window)
                            .insert(BrpEntity::new(SCOPE, "window.native"));
                    }
                });
            }
        },
    );
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    struct Params {
        disable_voice: bool,
    }
    #[derive(Component)]
    struct Dismiss(WidgetryMessageBoxResult);

    // RemoteLast runs after Winit has processed removed windows.
    // Closing here in Update keeps redraw events from targeting an already despawned window.
    app.add_systems(
        Update,
        |pending: Query<(Entity, &Dismiss)>, mut commands: Commands| {
            for (dialog, &Dismiss(choice)) in &pending {
                commands.queue(move |world: &mut World| {
                    if world.get::<VoiceError>(dialog).is_some() {
                        WidgetryMessageBox::resolve(world, dialog, choice)
                            .unwrap_or_else(|error| panic!("Cannot dismiss voice error: {error}"));
                    }
                });
            }
        },
    );
    register_method(
        app,
        "voice_error_dismiss",
        "Request dismissal of the voice failure dialog and optionally disable voice for the next startup. Returns whether the request was accepted.",
        |In(params): Request<Params>,
         dialogs: Query<Entity, (With<VoiceError>, Without<Dismiss>)>,
         mut commands: Commands| {
            let choice = if params?.disable_voice {
                WidgetryMessageBoxResult::Yes
            } else {
                WidgetryMessageBoxResult::No
            };
            let Ok(dialog) = dialogs.single() else {
                return Ok(false);
            };
            commands.entity(dialog).insert(Dismiss(choice));
            Ok(true)
        },
    );
}
