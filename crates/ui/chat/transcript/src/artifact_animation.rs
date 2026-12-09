use bevy::{asset::RenderAssetUsages, prelude::*, window::RequestRedraw};
use image::{DynamicImage, Frames, ImageResult};
use std::time::Duration;

pub(super) enum DecodedImage {
    Static(Image),
    Animated {
        frames: Vec<(Image, Duration)>,
        plays: Option<u32>,
    },
}

impl DecodedImage {
    pub fn from_frames(frames: Frames<'_>, plays: Option<u32>) -> ImageResult<Self> {
        let mut timeline = Vec::new();
        let mut end = Duration::ZERO;
        for frame in frames {
            let frame = frame?;
            end += Duration::from(frame.delay());
            timeline.push((render_image(frame.into_buffer().into()), end));
        }
        match timeline.len() {
            0 => Err(image::ImageError::IoError(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "动图没有可显示的帧。",
            ))),
            1 => Ok(Self::Static(timeline.swap_remove(0).0)),
            _ => Ok(Self::Animated {
                frames: timeline,
                plays,
            }),
        }
    }
}

pub(super) fn render_image(image: DynamicImage) -> Image {
    Image::from_dynamic(image, true, RenderAssetUsages::RENDER_WORLD)
}

#[derive(Component)]
pub(super) struct Animation {
    frames: Vec<(Handle<Image>, Duration)>,
    plays: Option<u32>,
    started: Duration,
    pub frame: usize,
    pub finished: bool,
}

impl Animation {
    pub fn new(
        frames: Vec<(Handle<Image>, Duration)>,
        plays: Option<u32>,
        started: Duration,
    ) -> Self {
        Self {
            frames,
            plays,
            started,
            frame: 0,
            finished: false,
        }
    }

    #[cfg(feature = "brp")]
    pub fn timing(&self) -> (Vec<f64>, Option<u32>) {
        let mut start = Duration::ZERO;
        let delays = self
            .frames
            .iter()
            .map(|(_, end)| {
                let delay = (*end - start).as_secs_f64();
                start = *end;
                delay
            })
            .collect();
        (delays, self.plays)
    }
}

pub(super) fn advance(
    mut images: Query<(&mut Animation, &mut ImageNode)>,
    time: Res<Time<Real>>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    for (mut animation, mut node) in &mut images {
        if animation.finished {
            continue;
        }
        let elapsed = (time.elapsed() - animation.started).as_nanos();
        let (_, end) = animation
            .frames
            .last()
            .unwrap_or_else(|| panic!("Animation has no frames"));
        let cycle = end.as_nanos();
        let finished = cycle == 0
            || animation
                .plays
                .is_some_and(|plays| elapsed / cycle >= u128::from(plays));
        let next = if finished {
            animation.frames.len() - 1
        } else {
            animation
                .frames
                .partition_point(|(_, end)| end.as_nanos() <= elapsed % cycle)
        };
        if animation.frame != next {
            node.image = animation.frames[next].0.clone();
            animation.frame = next;
        }
        animation.finished = finished;
        redraw.write(RequestRedraw);
    }
}
