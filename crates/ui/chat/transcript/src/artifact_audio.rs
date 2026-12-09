use crate::{
    artifact_playback::{self, Playback},
    artifacts::{self, MediaBlock},
    transcript,
};
use agentelier_ui_chat_session::Records;
use bevy::{
    prelude::*,
    tasks::{IoTaskPool, Task, futures::check_ready},
    ui::InteractionDisabled,
    window::RequestRedraw,
};
use bevy_widgetry::button::WidgetryButton;
use std::{sync::Arc, time::Duration};

const BARS: usize = 40;
const MIN_BAR_PCT: f32 = 7.0;
pub(super) const UNPLAYED: Color = Color::srgb_u8(0x8A, 0xAC, 0x9E);
const CARD: Color = Color::srgb_u8(0xEA, 0xF3, 0xEE);
pub(super) const WAVEFORM: usize = 1;
pub(super) const PLAY: usize = 0;
pub(super) const TIME: usize = 2;
pub(super) const STATUS: usize = 3;

#[derive(Component)]
pub(super) struct AudioCard {
    pub waveform: Waveform,
    pub playback: Playback,
    pub duration: Duration,
}

pub(super) enum Waveform {
    Pending,
    Loading(Task<std::io::Result<Vec<f32>>>),
    Ready,
    Failed,
}

pub(super) fn scene(duration: Duration, address: &str) -> impl Scene + use<> {
    let button_address = format!("{address}/play");
    let bars = (0..BARS).map(|_| bsn! {
        Pickable::IGNORE
        Node { flex_basis: px(0), flex_grow: 1.0, min_width: px(0), height: percent(MIN_BAR_PCT), border_radius: BorderRadius::all(px(2)) }
        BackgroundColor(UNPLAYED)
    }).collect::<Vec<_>>();
    bsn! {
        Name("ChatArtifactAudioCard")
        template(move |_| Ok(AudioCard { waveform: Waveform::Pending, playback: Playback::Idle, duration }))
        Node { width: percent(100), min_width: px(0), align_items: AlignItems::Center,
            column_gap: px(10), padding: UiRect::axes(px(8), px(5)), border_radius: BorderRadius::all(px(8)) }
        BackgroundColor(CARD)
        Children [
            Name("ChatArtifactPlay")
            @WidgetryButton { @children: bsn_list! {
                Text(artifact_playback::PLAY_ICON) Pickable::IGNORE @bevy_widgetry::text::WidgetryText
                template(|_| Ok(artifact_playback::PlayIcon))
            } }
            Node { width: px(34), height: px(32), min_height: px(32), flex_shrink: 0.0, padding: UiRect::ZERO }
            InteractionDisabled
            template(|_| Ok(AccessibleLabel::new("播放或暂停音频")))
            @artifacts::address_scene(button_address)
            on(artifact_playback::toggle)--
            Name("ChatArtifactWaveform") Pickable::IGNORE
            Node { height: px(28), min_width: px(0), flex_grow: 1.0, align_items: AlignItems::Center, column_gap: px(2) }
            Children [{bars}]--
            Text(time_label(Duration::ZERO, duration)) Pickable::IGNORE @transcript::message_ink()
            Node { flex_shrink: 0.0 }--
            Text::default() Pickable::IGNORE @transcript::message_ink()
            Node { display: Display::None, min_width: px(0), flex_grow: 1.0 }
        ]
    }
}

pub(super) fn time_label(position: Duration, duration: Duration) -> String {
    let clock = |time: Duration| {
        let seconds = time.as_secs();
        format!("{}:{:02}", seconds / 60, seconds % 60)
    };
    format!("{} / {}", clock(position), clock(duration))
}

pub(super) fn install(app: &mut App) {
    app.add_systems(
        Update,
        (
            start,
            finish,
            artifact_playback::update,
            artifact_playback::render,
        )
            .chain()
            .after(transcript::show_progress),
    );
    app.init_resource::<artifact_playback::ActiveAudio>();
}

fn start(
    mut cards: Query<(&ChildOf, &mut AudioCard), Added<AudioCard>>,
    media: Query<&MediaBlock>,
    records: Res<Records>,
) {
    for (parent, mut card) in &mut cards {
        let artifact = media
            .get(parent.parent())
            .ok()
            .and_then(|block| block.0.clone())
            .unwrap_or_else(|| panic!("Audio card has no artifact record"));
        let store = Arc::clone(records.sessions());
        card.waveform = Waveform::Loading(
            IoTaskPool::get().spawn(async move { store.artifact_waveform(&artifact, BARS) }),
        );
    }
}

fn finish(
    mut cards: Query<(&Children, &mut AudioCard)>,
    children: Query<&Children>,
    mut nodes: Query<&mut Node>,
    mut texts: Query<&mut Text>,
    mut redraw: MessageWriter<RequestRedraw>,
    mut commands: Commands,
) {
    for (parts, mut card) in &mut cards {
        let Waveform::Loading(task) = &mut card.waveform else {
            continue;
        };
        redraw.write(RequestRedraw);
        let Some(result) = check_ready(task) else {
            continue;
        };
        match result {
            Ok(peaks) => {
                let bars = children
                    .get(parts[WAVEFORM])
                    .unwrap_or_else(|error| panic!("Missing waveform bars: {error}"));
                assert_eq!(
                    peaks.len(),
                    bars.len(),
                    "Waveform dimensions differ from the audio card"
                );
                for (bar, peak) in bars.iter().zip(peaks) {
                    nodes
                        .get_mut(bar)
                        .unwrap_or_else(|error| panic!("Missing waveform bar: {error}"))
                        .height = percent((peak * 100.0).max(MIN_BAR_PCT));
                }
                card.waveform = Waveform::Ready;
                commands.entity(parts[PLAY]).remove::<InteractionDisabled>();
            }
            Err(error) => {
                let status = parts[STATUS];
                texts
                    .get_mut(status)
                    .unwrap_or_else(|error| panic!("Missing audio status: {error}"))
                    .0 = format!("音频无法加载：{error}");
                nodes
                    .get_mut(parts[WAVEFORM])
                    .unwrap_or_else(|error| panic!("Missing waveform: {error}"))
                    .display = Display::None;
                nodes
                    .get_mut(status)
                    .unwrap_or_else(|error| panic!("Missing audio status layout: {error}"))
                    .display = Display::Flex;
                card.waveform = Waveform::Failed;
            }
        }
    }
}
