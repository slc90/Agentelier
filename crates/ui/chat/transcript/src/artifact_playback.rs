use crate::{
    artifact_audio::{AudioCard, PLAY, STATUS, TIME, UNPLAYED, WAVEFORM, Waveform, time_label},
    artifacts::MediaBlock,
};
use agentelier_bridge_connection::{Artifact, SessionId, SessionStore};
use agentelier_ui_chat_session::{Chat, Records};
use bevy::{
    prelude::*,
    tasks::{IoTaskPool, Task, futures::check_ready},
    ui_widgets::Activate,
    window::RequestRedraw,
};
use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Player};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

pub(super) const PLAY_ICON: &str = "►";
const PAUSE_ICON: &str = "Ⅱ";
const PLAYED: Color = Color::srgb_u8(0x24, 0x57, 0x44);

#[derive(PartialEq, Eq)]
pub(super) enum Playback {
    Idle,
    Opening,
    Playing(Duration),
    Paused(Duration),
    Finished,
    Failed(String),
}

impl Playback {
    pub fn position(&self, duration: Duration) -> Duration {
        match self {
            Self::Playing(position) | Self::Paused(position) => *position,
            Self::Finished => duration,
            Self::Idle | Self::Opening | Self::Failed(_) => Duration::ZERO,
        }
    }
}

#[derive(Resource, Default)]
pub(super) struct ActiveAudio(Option<Active>);

#[derive(Component)]
pub(super) struct PlayIcon;

struct Active {
    card: Entity,
    session: SessionId,
    stage: Stage,
}

enum Stage {
    Opening(Task<Result<Output, String>>),
    Open(Output),
}

struct Output {
    player: Player,
    _sink: MixerDeviceSink,
    error: Arc<Mutex<Option<String>>>,
}

pub(super) fn toggle(
    event: On<Activate>,
    parents: Query<&ChildOf>,
    mut cards: Query<(&mut AudioCard, &ChildOf)>,
    media: Query<&MediaBlock>,
    records: Res<Records>,
    mut active: ResMut<ActiveAudio>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    let entity = parents
        .get(event.entity)
        .unwrap_or_else(|error| panic!("Missing play button parent: {error}"))
        .parent();
    let (mut card, root) = cards
        .get_mut(entity)
        .unwrap_or_else(|error| panic!("Missing audio card: {error}"));
    if !matches!(card.waveform, Waveform::Ready) {
        return;
    }
    redraw.write(RequestRedraw);
    if let Some(current) = &mut active.0
        && current.card == entity
    {
        match (&current.stage, &card.playback) {
            (Stage::Opening(_), Playback::Opening) => return,
            (Stage::Open(output), Playback::Playing(_)) => {
                output.player.pause();
                card.playback = Playback::Paused(output.player.get_pos().min(card.duration));
                tracing::info!(session = %current.session, "已暂停聊天音频");
                return;
            }
            (Stage::Open(output), Playback::Paused(position)) => {
                output.player.play();
                card.playback = Playback::Playing(*position);
                tracing::info!(session = %current.session, "已继续播放聊天音频");
                return;
            }
            (Stage::Open(_), Playback::Finished) => {}
            _ => panic!("Active audio does not match the playback card"),
        }
    }
    let artifact = media
        .get(root.parent())
        .ok()
        .and_then(|block| block.0.clone())
        .unwrap_or_else(|| panic!("Audio card has no artifact record"));
    card.playback = Playback::Opening;
    if let Some(previous) = active.0.take()
        && previous.card != entity
        && let Ok((mut old, _)) = cards.get_mut(previous.card)
    {
        old.playback = Playback::Idle;
    }
    let store = Arc::clone(records.sessions());
    let session = artifact.origin.session;
    let task = IoTaskPool::get().spawn(async move { open(&store, &artifact) });
    active.0 = Some(Active {
        card: entity,
        session,
        stage: Stage::Opening(task),
    });
}

fn open(store: &SessionStore, artifact: &Artifact) -> Result<Output, String> {
    let file = store
        .open_artifact(artifact.origin.session, artifact.id)
        .map_err(|reason| format!("无法读取音频原件：{reason}"))?;
    let decoder = Decoder::try_from(file).map_err(|reason| format!("无法解码音频：{reason}"))?;
    let error = Arc::new(Mutex::new(None));
    let device_error = Arc::clone(&error);
    let mut sink = DeviceSinkBuilder::from_default_device()
        .and_then(|builder| {
            builder
                .with_error_callback(move |reason| {
                    let mut error = device_error
                        .lock()
                        .unwrap_or_else(|_| panic!("Audio device error lock was poisoned"));
                    *error = Some(reason.to_string());
                })
                .open_stream()
        })
        .map_err(|reason| format!("无法打开音频输出设备：{reason}"))?;
    sink.log_on_drop(false);
    let player = Player::connect_new(sink.mixer());
    player.pause();
    player.append(decoder);
    Ok(Output {
        player,
        _sink: sink,
        error,
    })
}

pub(super) fn update(
    mut active: ResMut<ActiveAudio>,
    chat: Res<Chat>,
    mut cards: Query<&mut AudioCard>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    let Some(current) = &mut active.0 else {
        return;
    };
    let session = current.session;
    let Ok(mut card) = cards.get_mut(current.card) else {
        active.0 = None;
        return;
    };
    if chat.session().is_none_or(|selected| selected.id != session) {
        card.playback = Playback::Idle;
        active.0 = None;
        return;
    }
    let next = match &mut current.stage {
        Stage::Opening(task) => {
            redraw.write(RequestRedraw);
            let Some(result) = check_ready(task) else {
                return;
            };
            match result {
                Ok(output) => {
                    output.player.play();
                    current.stage = Stage::Open(output);
                    tracing::info!(%session, "已开始播放聊天音频");
                    Playback::Playing(Duration::ZERO)
                }
                Err(reason) => Playback::Failed(reason),
            }
        }
        Stage::Open(output) => {
            let error = output
                .error
                .lock()
                .unwrap_or_else(|_| panic!("Audio device error lock was poisoned"))
                .take();
            if let Some(reason) = error {
                Playback::Failed(format!("音频输出中断：{reason}"))
            } else if output.player.empty() && !output.player.is_paused() {
                Playback::Finished
            } else if output.player.is_paused() {
                Playback::Paused(output.player.get_pos().min(card.duration))
            } else {
                redraw.write(RequestRedraw);
                Playback::Playing(output.player.get_pos().min(card.duration))
            }
        }
    };
    if let Playback::Failed(reason) = &next {
        tracing::error!(%session, error = %reason, "聊天音频播放失败");
        active.0 = None;
    }
    card.map_unchanged(|card| &mut card.playback)
        .set_if_neq(next);
}

pub(super) fn render(
    cards: Query<(&AudioCard, &Children), Changed<AudioCard>>,
    children: Query<&Children>,
    icons: Query<(), With<PlayIcon>>,
    mut nodes: Query<&mut Node>,
    mut texts: Query<&mut Text>,
    mut colors: Query<&mut BackgroundColor>,
) {
    for (card, parts) in &cards {
        if !matches!(card.waveform, Waveform::Ready) {
            continue;
        }
        let position = card.playback.position(card.duration);
        let icon = if matches!(card.playback, Playback::Playing(_)) {
            PAUSE_ICON
        } else {
            PLAY_ICON
        };
        let button_label = children
            .iter_descendants(parts[PLAY])
            .find(|&child| icons.contains(child))
            .unwrap_or_else(|| panic!("Missing play button icon"));
        texts
            .get_mut(button_label)
            .unwrap_or_else(|error| panic!("Missing play icon: {error}"))
            .map_unchanged(|text| &mut text.0)
            .set_if_neq(icon.to_owned());
        texts
            .get_mut(parts[TIME])
            .unwrap_or_else(|error| panic!("Missing playback time label: {error}"))
            .map_unchanged(|text| &mut text.0)
            .set_if_neq(time_label(position, card.duration));
        let (status, status_display, wave_display) = match &card.playback {
            Playback::Failed(reason) => (
                format!("音频无法播放：{reason}"),
                Display::Flex,
                Display::None,
            ),
            _ => (String::new(), Display::None, Display::Flex),
        };
        texts
            .get_mut(parts[STATUS])
            .unwrap_or_else(|error| panic!("Missing playback status label: {error}"))
            .map_unchanged(|text| &mut text.0)
            .set_if_neq(status);
        for (entity, display) in [
            (parts[STATUS], status_display),
            (parts[WAVEFORM], wave_display),
        ] {
            nodes
                .get_mut(entity)
                .unwrap_or_else(|error| panic!("Missing audio card layout: {error}"))
                .map_unchanged(|node| &mut node.display)
                .set_if_neq(display);
        }
        let bars = children
            .get(parts[WAVEFORM])
            .unwrap_or_else(|error| panic!("Missing playback waveform: {error}"));
        let played = (position.as_secs_f64() / card.duration.as_secs_f64() * bars.len() as f64)
            .floor() as usize;
        for (index, bar) in bars.iter().enumerate() {
            let color = if index < played { PLAYED } else { UNPLAYED };
            colors
                .get_mut(bar)
                .unwrap_or_else(|error| panic!("Missing waveform bar color: {error}"))
                .set_if_neq(BackgroundColor(color));
        }
    }
}
