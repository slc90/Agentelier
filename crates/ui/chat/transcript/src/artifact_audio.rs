use crate::{
    artifact_playback::{self, Playback, PlaybackIcon},
    transcript,
};
use agentelier_bridge_connection::{Artifact, ArtifactMedia, UserAudio};
use agentelier_ui_chat_session::address_scene;
use agentelier_ui_chat_session::{AudioPreview, Records};
use agentelier_ui_theme::{CONTROL, MUTED, Wash, surface};
use bevy::{
    prelude::*,
    tasks::{IoTaskPool, Task, futures::check_ready},
    ui::{InteractionDisabled, UiSystems},
    window::RequestRedraw,
};
use bevy_widgetry::{
    button::WidgetryButton,
    icon::{WidgetryIcon, WidgetryIconColorOverrides, WidgetryIconStateColorOverrides},
    scene::WidgetrySceneCommandsExt,
};
use std::{sync::Arc, time::Duration};

mod waveform;

const TIMELINE_SURFACE: Color = Color::srgb_u8(0xF3, 0xEB, 0xFA);
const SHORT_TIME_WIDTH: f32 = 90.0;
const MINUTE_DIGIT_WIDTH: f32 = 11.0;
const BUTTON_SIZE: f32 = 34.0;
const ICON_SIZE: u32 = 22;
pub(super) const PLAY: usize = 0;
pub(super) const TIMELINE: usize = 1;
pub(super) const WAVEFORM: usize = 0;
pub(super) const TIME: usize = 1;
pub(super) const STATUS: usize = 2;

#[derive(Clone)]
pub(super) enum AudioSource {
    Artifact(Artifact),
    Attachment(UserAudio),
}

#[derive(Component)]
pub(super) struct AudioCard {
    pub source: AudioSource,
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

pub(super) fn scene(source: AudioSource, address: &str) -> impl Scene + use<> {
    let duration = match &source {
        AudioSource::Artifact(artifact) => match artifact.media {
            ArtifactMedia::Audio { duration, .. } => duration,
            ArtifactMedia::Image { .. } => panic!("Audio player received an image"),
        },
        AudioSource::Attachment(audio) => audio.duration,
    };
    let play = play_button(format!("{address}/play"));
    let time = time_label(Duration::ZERO, duration);
    // Even a one-pixel change in the remaining width can regroup waveform peaks.
    let extra_digits = (duration.as_secs() / 60).max(1).ilog10();
    let time_width = SHORT_TIME_WIDTH + 2.0 * extra_digits as f32 * MINUTE_DIGIT_WIDTH;
    bsn! {
        Name("ChatArtifactAudioCard")
        template(move |_| Ok(AudioCard { source: source.clone(), waveform: Waveform::Pending, playback: Playback::Idle, duration }))
        Node { width: percent(100), min_width: px(0), align_items: AlignItems::Center, column_gap: px(8) }
        Children [
            @play--
            Name("ChatArtifactAudioTimeline")
            Node { min_width: px(0), min_height: px(BUTTON_SIZE), flex_grow: 1.0,
                align_items: AlignItems::Center, column_gap: px(10), padding: UiRect::axes(px(9), px(4)),
                border_radius: BorderRadius::all(px(13)) }
            BackgroundColor(TIMELINE_SURFACE) @surface(Wash::Paper)
            Children [
                @waveform::scene()--
                Text(time) Pickable::IGNORE @agentelier_markdown::message_ink()
                TextLayout { justify: bevy::text::Justify::Right, linebreak: bevy::text::LineBreak::NoWrap }
                Node { width: px(time_width), flex_shrink: 0.0 }--
                Text::default() Pickable::IGNORE @agentelier_markdown::message_ink()
                Node { display: Display::None, min_width: px(0), flex_grow: 1.0 }
            ]
        ]
    }
}

fn play_button(address: String) -> impl Scene {
    bsn! {
        Name("ChatArtifactPlay")
        @WidgetryButton {
            @children: bsn_list! {
                Pickable::IGNORE
                Node { width: px(ICON_SIZE as f32), height: px(ICON_SIZE as f32), flex_shrink: 0.0 }
                Children [ @playback_icon(PlaybackIcon::Play)-- @playback_icon(PlaybackIcon::Pause) ]
            }
        }
        Node { width: px(BUTTON_SIZE), height: px(BUTTON_SIZE), flex_shrink: 0.0, padding: UiRect::ZERO,
            border: UiRect::ZERO, border_radius: BorderRadius::all(percent(50)) }
        @surface(Wash::Glaze) InteractionDisabled
        template(|_| Ok(AccessibleLabel::new("播放或暂停音频")))
        @address_scene(address)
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
            foreground: Some(CONTROL),
        },
        disabled: WidgetryIconStateColorOverrides {
            foreground: Some(MUTED),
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
            mount,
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

fn mount(previews: Query<(Entity, &AudioPreview), Added<AudioPreview>>, mut commands: Commands) {
    for (parent, preview) in &previews {
        let player = commands
            .spawn_scene_with_error_handler(scene(
                AudioSource::Attachment(preview.audio.clone()),
                &preview.address,
            ))
            .id();
        commands.entity(parent).add_child(player);
    }
}

fn start(mut cards: Query<&mut AudioCard, Added<AudioCard>>, records: Res<Records>) {
    for mut card in &mut cards {
        let source = card.source.clone();
        let store = Arc::clone(records.sessions());
        card.waveform = Waveform::Loading(IoTaskPool::get().spawn(async move {
            match source {
                AudioSource::Artifact(artifact) => {
                    store.artifact_waveform(&artifact, waveform::PEAK_COUNT)
                }
                AudioSource::Attachment(audio) => audio.waveform(waveform::PEAK_COUNT),
            }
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
