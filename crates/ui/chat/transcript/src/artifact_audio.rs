use crate::{
    artifact_playback::{self, Playback, PlaybackIcon},
    artifacts::{self, MediaBlock},
    transcript,
};
use agentelier_ui_chat_session::Records;
use bevy::{
    prelude::*,
    tasks::{IoTaskPool, Task, futures::check_ready},
    ui::{InteractionDisabled, UiSystems},
    window::RequestRedraw,
};
use bevy_widgetry::{
    button::{WidgetryButton, WidgetryButtonColorOverrides, WidgetryButtonStateColorOverrides},
    icon::{WidgetryIcon, WidgetryIconColorOverrides, WidgetryIconStateColorOverrides},
};
use std::{sync::Arc, time::Duration};

mod waveform;

const TIMELINE_SURFACE: Color = Color::srgb_u8(0xEA, 0xF3, 0xEE);
const BUTTON_SIZE: f32 = 34.0;
const ICON_SIZE: u32 = 22;
const BUTTON_SAGE: Color = Color::srgb_u8(0x9D, 0xB1, 0x9A);
const BUTTON_HOVER: Color = Color::srgb_u8(0xAF, 0xC0, 0xAC);
const BUTTON_PRESSED: Color = Color::srgb_u8(0x88, 0xA1, 0x86);
pub(super) const PLAY: usize = 0;
pub(super) const TIMELINE: usize = 1;
pub(super) const WAVEFORM: usize = 0;
pub(super) const TIME: usize = 1;
pub(super) const STATUS: usize = 2;

#[derive(Component)]
pub(super) struct AudioCard {
    pub waveform: Waveform,
    pub playback: Playback,
    pub duration: Duration,
}

pub(super) enum Waveform {
    Pending,
    Loading(Task<std::io::Result<Vec<f32>>>),
    Ready(Vec<f32>),
    Failed,
}

pub(super) fn scene(duration: Duration, address: &str) -> impl Scene + use<> {
    let play = play_button(format!("{address}/play"));
    let time = time_label(Duration::ZERO, duration);
    bsn! {
        Name("ChatArtifactAudioCard")
        template(move |_| Ok(AudioCard { waveform: Waveform::Pending, playback: Playback::Idle, duration }))
        Node { width: percent(100), min_width: px(0), align_items: AlignItems::Center, column_gap: px(8) }
        Children [
            @play--
            Name("ChatArtifactAudioTimeline")
            Node { min_width: px(0), min_height: px(BUTTON_SIZE), flex_grow: 1.0,
                align_items: AlignItems::Center, column_gap: px(10), padding: UiRect::axes(px(9), px(4)),
                border_radius: BorderRadius::all(px(6)) }
            BackgroundColor(TIMELINE_SURFACE)
            Children [
                @waveform::scene()--
                Text(time) Pickable::IGNORE @transcript::message_ink()
                Node { flex_shrink: 0.0 }--
                Text::default() Pickable::IGNORE @transcript::message_ink()
                Node { display: Display::None, min_width: px(0), flex_grow: 1.0 }
            ]
        ]
    }
}

fn play_button(address: String) -> impl Scene {
    let state = |background| WidgetryButtonStateColorOverrides {
        background: Some(background),
        border: Some(Color::NONE),
        foreground: Some(Color::BLACK),
    };
    let colors = WidgetryButtonColorOverrides {
        normal: state(BUTTON_SAGE),
        hovered: state(BUTTON_HOVER),
        pressed: state(BUTTON_PRESSED),
        disabled: state(BUTTON_SAGE),
    };
    bsn! {
        Name("ChatArtifactPlay")
        @WidgetryButton {
            @colors: colors,
            @children: bsn_list! {
                Pickable::IGNORE
                Node { width: px(ICON_SIZE as f32), height: px(ICON_SIZE as f32), flex_shrink: 0.0 }
                Children [ @playback_icon(PlaybackIcon::Play)-- @playback_icon(PlaybackIcon::Pause) ]
            }
        }
        Node { width: px(BUTTON_SIZE), height: px(BUTTON_SIZE), flex_shrink: 0.0, padding: UiRect::ZERO,
            border: UiRect::ZERO, border_radius: BorderRadius::all(percent(50)) }
        InteractionDisabled
        template(|_| Ok(AccessibleLabel::new("播放或暂停音频")))
        @artifacts::address_scene(address)
        on(artifact_playback::toggle)
    }
}

fn playback_icon(icon: PlaybackIcon) -> impl Scene {
    let (path, visibility) = match icon {
        PlaybackIcon::Play => (
            agentelier_ui_assets::audio_play_icon(),
            Visibility::Inherited,
        ),
        PlaybackIcon::Pause => (agentelier_ui_assets::audio_pause_icon(), Visibility::Hidden),
    };
    let colors = WidgetryIconColorOverrides {
        normal: WidgetryIconStateColorOverrides {
            foreground: Some(Color::BLACK),
        },
        disabled: WidgetryIconStateColorOverrides {
            foreground: Some(Color::BLACK),
        },
    };
    bsn! {
        @WidgetryIcon { @path: path, @max_size: {Some(UVec2::splat(ICON_SIZE))}, @colors: colors }
        Pickable::IGNORE
        template(move |_| Ok(icon))
        template(move |_| Ok(visibility))
        Node { position_type: PositionType::Absolute, left: px(0), top: px(0), width: percent(100), height: percent(100) }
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
    app.add_systems(PostUpdate, waveform::render.after(UiSystems::Layout));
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
        card.waveform = Waveform::Loading(IoTaskPool::get().spawn(async move {
            store
                .artifact_waveform(&artifact, waveform::PEAK_COUNT)
                .map(waveform::normalize)
        }));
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
                card.waveform = Waveform::Ready(peaks);
                commands.entity(parts[PLAY]).remove::<InteractionDisabled>();
            }
            Err(error) => {
                let timeline = children
                    .get(parts[TIMELINE])
                    .unwrap_or_else(|error| panic!("Missing audio timeline: {error}"));
                let status = timeline[STATUS];
                texts
                    .get_mut(status)
                    .unwrap_or_else(|error| panic!("Missing audio status: {error}"))
                    .0 = format!("音频无法加载：{error}");
                nodes
                    .get_mut(timeline[WAVEFORM])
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
