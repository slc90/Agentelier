use crate::artifact_audio::{
    AudioCard, AudioSource, PLAY, STATUS, TIME, TIMELINE, WAVEFORM, Waveform, time_label,
};
use agentelier_bridge_connection::{SessionId, SessionStore};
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

#[derive(Clone, Copy, Component, PartialEq, Eq)]
pub(super) enum PlaybackIcon {
    Play,
    Pause,
}

struct Active {
    card: Entity,
    session: Option<SessionId>,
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
    mut cards: Query<&mut AudioCard>,
    chat: Res<Chat>,
    records: Res<Records>,
    mut active: ResMut<ActiveAudio>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    let entity = parents
        .get(event.entity)
        .unwrap_or_else(|error| panic!("Missing play button parent: {error}"))
        .parent();
    let mut card = cards
        .get_mut(entity)
        .unwrap_or_else(|error| panic!("Missing audio card: {error}"));
    if !matches!(card.waveform, Waveform::Ready(_)) {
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
                tracing::info!(session = ?current.session, "已暂停聊天音频");
                return;
            }
            (Stage::Open(output), Playback::Paused(position)) => {
                output.player.play();
                card.playback = Playback::Playing(*position);
                tracing::info!(session = ?current.session, "已继续播放聊天音频");
                return;
            }
            (Stage::Open(_), Playback::Finished) => {}
            _ => panic!("Active audio does not match the playback card"),
        }
    }
    let source = card.source.clone();
    card.playback = Playback::Opening;
    if let Some(previous) = active.0.take()
        && previous.card != entity
        && let Ok(mut old) = cards.get_mut(previous.card)
    {
        old.playback = Playback::Idle;
    }
    let store = Arc::clone(records.sessions());
    let session = match &source {
        AudioSource::Artifact(artifact) => Some(artifact.origin.session),
        AudioSource::Attachment(_) => chat.session().map(|selected| selected.id),
    };
    let task = IoTaskPool::get().spawn(async move { open(&store, source) });
    active.0 = Some(Active {
        card: entity,
        session,
        stage: Stage::Opening(task),
    });
}

fn open(store: &SessionStore, source: AudioSource) -> Result<Output, String> {
    match source {
        AudioSource::Artifact(artifact) => {
            let file = store
                .open_artifact(artifact.origin.session, artifact.id)
                .map_err(|reason| format!("无法读取音频原件：{reason}"))?;
            output(Decoder::try_from(file).map_err(|reason| format!("无法解码音频：{reason}"))?)
        }
        AudioSource::Attachment(audio) => {
            let bytes = audio
                .original()
                .map_err(|reason| format!("无法读取音频附件：{reason}"))?;
            output(Decoder::try_from(bytes).map_err(|reason| format!("无法解码音频：{reason}"))?)
        }
    }
}

fn output(decoder: impl rodio::Source + Send + 'static) -> Result<Output, String> {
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
    #[cfg(feature = "brp")]
    if std::env::var_os("AGENTELIER_MUTE_AUDIO").as_deref() == Some(std::ffi::OsStr::new("1")) {
        player.set_volume(0.0);
    }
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
    if chat.session().map(|selected| selected.id) != session {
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
                    tracing::info!(?session, "已开始播放聊天音频");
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
        tracing::error!(?session, error = %reason, "聊天音频播放失败");
        active.0 = None;
    }
    card.map_unchanged(|card| &mut card.playback)
        .set_if_neq(next);
}

pub(super) fn render(
    cards: Query<(&AudioCard, &Children), Changed<AudioCard>>,
    children: Query<&Children>,
    mut icons: Query<(&PlaybackIcon, &mut Visibility)>,
    mut nodes: Query<&mut Node>,
    mut texts: Query<&mut Text>,
) {
    for (card, parts) in &cards {
        if !matches!(card.waveform, Waveform::Ready(_)) {
            continue;
        }
        let timeline = children
            .get(parts[TIMELINE])
            .unwrap_or_else(|error| panic!("Missing audio timeline: {error}"));
        let position = card.playback.position(card.duration);
        let visible_icon = if matches!(card.playback, Playback::Playing(_)) {
            PlaybackIcon::Pause
        } else {
            PlaybackIcon::Play
        };
        for entity in children.iter_descendants(parts[PLAY]) {
            if let Ok((&icon, mut visibility)) = icons.get_mut(entity) {
                visibility.set_if_neq(if icon == visible_icon {
                    Visibility::Inherited
                } else {
                    Visibility::Hidden
                });
            }
        }
        texts
            .get_mut(timeline[TIME])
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
            .get_mut(timeline[STATUS])
            .unwrap_or_else(|error| panic!("Missing playback status label: {error}"))
            .map_unchanged(|text| &mut text.0)
            .set_if_neq(status);
        for (entity, display) in [
            (timeline[STATUS], status_display),
            (timeline[WAVEFORM], wave_display),
        ] {
            nodes
                .get_mut(entity)
                .unwrap_or_else(|error| panic!("Missing audio card layout: {error}"))
                .map_unchanged(|node| &mut node.display)
                .set_if_neq(display);
        }
    }
}
