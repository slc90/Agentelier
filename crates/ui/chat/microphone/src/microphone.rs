use agentelier_bridge_connection::{ChatChannel, ChatFileScope, Microphone, MicrophoneEvent};
use agentelier_ui_agent_host::{AgentHost, MicrophoneMode, MicrophoneStatus, SpeakerEnrollment};
use agentelier_ui_chat_session::{
    Chat, ReadingPosition, ReadingView, SessionSystems, submit_microphone,
};
use agentelier_ui_config::AppConfig;
use bevy::{prelude::*, window::PrimaryWindow};

#[derive(Resource, Default)]
struct Input(Option<Capture>);

struct Capture {
    filtered: bool,
    device: Microphone,
    target: Target,
}

#[derive(PartialEq)]
struct Target {
    revision: u64,
    channel: ChatChannel,
    scope: Option<ChatFileScope>,
}

impl Target {
    fn current(chat: &Chat) -> Option<Self> {
        if chat.loading().is_some()
            || chat.selection()?.model != "gpt-6.3-astra"
            || chat
                .session()
                .is_some_and(|session| session.send_restriction().is_some())
        {
            return None;
        }
        Some(Self {
            revision: chat.session_open_revision(),
            channel: chat.channel(),
            scope: chat.file_scope(),
        })
    }
}

pub struct MicrophonePlugin;

impl Plugin for MicrophonePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Input>()
            .add_systems(Update, poll.after(SessionSystems));
    }
}

fn poll(world: &mut World) {
    if world.resource::<SpeakerEnrollment>().device.is_some() {
        world.resource_mut::<Input>().0 = None;
        world
            .resource_mut::<MicrophoneStatus>()
            .set_if_neq(MicrophoneStatus::Enrolling);
        return;
    }
    if !world.resource::<AppConfig>().microphone_enabled()
        || world.resource::<AgentHost>().is_closing()
    {
        if *world.resource::<MicrophoneStatus>() != MicrophoneStatus::Off {
            world.resource_mut::<Input>().0 = None;
            *world.resource_mut::<MicrophoneStatus>() = MicrophoneStatus::Off;
        }
        return;
    }
    if *world.resource::<MicrophoneStatus>() == MicrophoneStatus::Failed {
        return;
    }
    let visible = world
        .query_filtered::<&Window, With<PrimaryWindow>>()
        .single(world)
        .is_ok_and(|w| w.visible);
    let target = visible
        .then(|| Target::current(world.resource::<Chat>()))
        .flatten();
    let Some(target) = target else {
        world.resource_mut::<Input>().0 = None;
        world
            .resource_mut::<MicrophoneStatus>()
            .set_if_neq(MicrophoneStatus::Waiting);
        return;
    };
    let filtered = world.resource::<AppConfig>().speaker_filter();
    world.resource_scope(|world, input: Mut<Input>| {
        let slot = &mut input.into_inner().0;
        if slot
            .as_ref()
            .is_none_or(|capture| capture.target != target || capture.filtered != filtered)
        {
            // Drop the receiver before rebinding so queued audio cannot cross sessions.
            *slot = None;
            let mode = if filtered {
                let Some(profile) = world.resource::<AppConfig>().speaker_profile() else {
                    failed(world, "请先录入声纹".to_owned());
                    return;
                };
                MicrophoneMode::Verify(profile.into())
            } else {
                MicrophoneMode::Anyone
            };
            match AgentHost::open_microphone(world, mode) {
                Ok(device) => {
                    *slot = Some(Capture {
                        device,
                        target,
                        filtered,
                    });
                    *world.resource_mut::<MicrophoneStatus>() = MicrophoneStatus::Opening;
                }
                Err(error) => {
                    failed(world, error.to_string());
                }
            }
            return;
        }
        let capture = slot
            .as_mut()
            .unwrap_or_else(|| panic!("Missing microphone after target check"));
        while let Some(event) = capture.device.poll() {
            let status = match event {
                MicrophoneEvent::Filtered => MicrophoneStatus::Filtered,
                MicrophoneEvent::Progress(_) | MicrophoneEvent::Enrolled(_) => {
                    unreachable!("Enrollment event in chat capture")
                }
                MicrophoneEvent::Listening => MicrophoneStatus::Listening,
                MicrophoneEvent::Speaking => MicrophoneStatus::Speaking,
                MicrophoneEvent::Playback => MicrophoneStatus::Playback,
                MicrophoneEvent::Failed(error) => {
                    *slot = None;
                    failed(world, error);
                    return;
                }
                MicrophoneEvent::Message { wav, seconds } => {
                    if !submit_microphone(world, wav, seconds) {
                        *slot = None;
                        *world.resource_mut::<MicrophoneStatus>() = MicrophoneStatus::Failed;
                        return;
                    }
                    // The first accepted utterance promotes the draft to its own session.
                    let Some(target) = Target::current(world.resource::<Chat>()) else {
                        *slot = None;
                        *world.resource_mut::<MicrophoneStatus>() = MicrophoneStatus::Waiting;
                        return;
                    };
                    capture.target = target;
                    world.resource_mut::<Chat>().dismiss_status();
                    let reading = *world.resource::<ReadingView>();
                    (reading.restore)(world, ReadingPosition::Bottom);
                    continue;
                }
            };
            *world.resource_mut::<MicrophoneStatus>() = status;
        }
    });
}

fn failed(world: &mut World, reason: String) {
    *world.resource_mut::<MicrophoneStatus>() = MicrophoneStatus::Failed;
    world
        .resource_mut::<Chat>()
        .set_feedback(format!("麦克风收音已停止。{reason}"));
}
