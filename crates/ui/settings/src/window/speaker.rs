use super::{
    SettingsWindow,
    switches::{Setting, SwitchFeedback},
};
use agentelier_ui_agent_host::{AgentHost, MicrophoneEvent, MicrophoneMode, SpeakerEnrollment};
use agentelier_ui_config::{AppConfig, ConfigFile};
use agentelier_ui_runtime::window::WindowClosePhase;
use agentelier_ui_theme::secondary_button;
use bevy::{prelude::*, ui_widgets::Activate};
use bevy_widgetry::text::WidgetryText;
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(90);

#[derive(Resource, Default)]
struct Deadline(Option<Instant>);

#[derive(Component)]
struct EnrollLabel;

#[derive(Component)]
struct Clear;

pub(super) fn install(app: &mut App) {
    app.init_resource::<Deadline>()
        .add_systems(Update, (receive, display).chain());
}

pub(super) fn controls() -> impl SceneList {
    bsn_list! {
        Name("SettingsSpeakerEnroll")
        @secondary_button(bsn_list! {Text("录入声纹") WidgetryText template(|_| Ok(EnrollLabel))})
        Node { margin: UiRect::left(px(16)) }
        on(|_: On<Activate>, mut commands: Commands| commands.queue(toggle))--
        Name("SettingsSpeakerClear") template(|_| Ok(Clear))
        @secondary_button(bsn_list! {Text("删除声纹") WidgetryText})
        Node { margin: UiRect::left(px(10)), display: Display::None }
        on(clear)
    }
}

fn toggle(world: &mut World) {
    if world.resource::<AgentHost>().is_closing() {
        return;
    }
    for mut feedback in world.query::<&mut SwitchFeedback>().iter_mut(world) {
        if feedback.setting == Setting::Speaker {
            feedback.error = None;
        }
    }
    if world
        .resource_mut::<SpeakerEnrollment>()
        .device
        .take()
        .is_some()
    {
        world.resource_mut::<SpeakerEnrollment>().feedback = "已取消录入，原设置不变".to_owned();
        return;
    }
    match AgentHost::open_microphone(world, MicrophoneMode::Enroll) {
        Ok(device) => {
            world.resource_mut::<Deadline>().0 = Some(Instant::now() + TIMEOUT);
            let mut enrollment = world.resource_mut::<SpeakerEnrollment>();
            enrollment.device = Some(device);
            enrollment.feedback = "正在准备本地声纹模型…".to_owned();
        }
        Err(error) => {
            world.resource_mut::<SpeakerEnrollment>().feedback = format!("无法启动录入：{error}")
        }
    }
}

fn clear(
    _: On<Activate>,
    mut enrollment: ResMut<SpeakerEnrollment>,
    mut config: ResMut<AppConfig>,
    file: Res<ConfigFile>,
) {
    if enrollment.device.is_some() || config.speaker_profile().is_none() {
        return;
    }
    enrollment.feedback = match config.save_speaker_profile(&file, None) {
        Ok(()) => "已删除本机声纹".to_owned(),
        Err(error) => format!("无法删除声纹：{error}"),
    };
}

fn receive(
    mut enrollment: ResMut<SpeakerEnrollment>,
    deadline: Res<Deadline>,
    host: Res<AgentHost>,
    windows: Query<(), (With<SettingsWindow>, Without<WindowClosePhase>)>,
    mut config: ResMut<AppConfig>,
    file: Res<ConfigFile>,
) {
    if enrollment.device.is_none() {
        return;
    }
    if windows.is_empty() || host.is_closing() {
        *enrollment = default();
        return;
    }
    if deadline.0.is_some_and(|end| Instant::now() >= end) {
        enrollment.device = None;
        enrollment.feedback = "录入超时，原设置不变".to_owned();
        return;
    }
    while let Some(event) = enrollment.device.as_mut().and_then(|device| device.poll()) {
        match event {
            MicrophoneEvent::Listening | MicrophoneEvent::Speaking | MicrophoneEvent::Playback => {}
            MicrophoneEvent::Progress(hint) => enrollment.feedback = hint,
            MicrophoneEvent::Enrolled(profile) => {
                enrollment.device = None;
                enrollment.feedback = match config.save_speaker_profile(&file, Some(profile)) {
                    Ok(()) => "声纹已保存在本机".to_owned(),
                    Err(error) => format!("声纹保存失败：{error}"),
                };
                return;
            }
            MicrophoneEvent::Failed(error) => {
                enrollment.device = None;
                enrollment.feedback = format!("录入失败：{error}");
                return;
            }
            MicrophoneEvent::Filtered | MicrophoneEvent::Message { .. } => {
                unreachable!("Chat message in speaker enrollment")
            }
        }
    }
}

fn display(
    config: Res<AppConfig>,
    enrollment: Res<SpeakerEnrollment>,
    mut labels: Query<&mut Text, With<EnrollLabel>>,
    mut clear: Query<&mut Node, With<Clear>>,
) {
    let saved = config.speaker_profile().is_some();
    let recording = enrollment.device.is_some();
    let label = if recording {
        "取消录入"
    } else if saved {
        "重新录入"
    } else {
        "录入声纹"
    };
    for mut text in &mut labels {
        if text.0 != label {
            text.0 = label.to_owned();
        }
    }
    for mut node in &mut clear {
        let next = if !recording && saved {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != next {
            node.display = next;
        }
    }
}
