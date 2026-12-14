use agentelier_ui_runtime::viewport::intersects_view;
use bevy::{
    asset::RenderAssetUsages,
    prelude::*,
    ui::{CalculatedClip, ComputedUiRenderTargetInfo, UiGlobalTransform},
    window::RequestRedraw,
};
use image::{
    AnimationDecoder, DynamicImage, Frames, ImageFormat, ImageResult,
    codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder},
};
use std::{
    io::Cursor,
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    },
    time::Duration,
};

const PREFETCH_FRAMES: usize = 1;

#[derive(Clone)]
pub(super) struct Source {
    bytes: Arc<[u8]>,
    format: ImageFormat,
    plays: Option<u32>,
}

impl Source {
    fn frames(&self) -> ImageResult<Frames<'_>> {
        let data = Cursor::new(self.bytes.as_ref());
        Ok(match self.format {
            ImageFormat::Gif => GifDecoder::new(data)?.into_frames(),
            ImageFormat::Png => PngDecoder::new(data)?.apng()?.into_frames(),
            ImageFormat::WebP => WebPDecoder::new(data)?.into_frames(),
            _ => unreachable!("Unexpected animated format {:?}", self.format),
        })
    }

    fn stream(&self) -> Stream {
        let (sender, receiver) = mpsc::sync_channel(PREFETCH_FRAMES);
        let source = self.clone();
        std::thread::Builder::new()
            .name("image-playback".into())
            .spawn(move || {
                tracing::debug!(format=?source.format,"开始动图预取");
                if let Err(error) = source.decode(&sender)
                    && sender.send(Err(error.to_string())).is_err()
                {
                    tracing::debug!("解码失败时动图已卸载");
                }
                tracing::debug!(format=?source.format,"动图预取结束");
            })
            .unwrap_or_else(|error| panic!("Cannot start image playback: {error}"));
        Arc::new(Mutex::new(receiver))
    }

    fn decode(&self, sender: &SyncSender<Result<Frame, String>>) -> ImageResult<()> {
        for play in 0u64.. {
            if self.plays.is_some_and(|count| play >= u64::from(count)) {
                break;
            }
            let mut timed = false;
            for (index, frame) in self.frames()?.enumerate() {
                let frame = frame?;
                let delay = Duration::from(frame.delay());
                timed |= !delay.is_zero();
                if play == 0 && index == 0 {
                    continue;
                }
                let image = (index != 0).then(|| render_image(frame.into_buffer().into()));
                if sender
                    .send(Ok(Frame {
                        index,
                        delay,
                        image,
                    }))
                    .is_err()
                {
                    return Ok(());
                }
            }
            if !timed {
                break;
            }
        }
        Ok(())
    }
}

struct Frame {
    index: usize,
    delay: Duration,
    image: Option<Image>,
}

type Stream = Arc<Mutex<Receiver<Result<Frame, String>>>>;

pub(super) enum DecodedImage {
    Static(Image),
    Animated {
        first: Image,
        delay: Duration,
        source: Source,
    },
}

impl DecodedImage {
    pub fn mount(
        self,
        images: &mut Assets<Image>,
        started: Duration,
    ) -> (ImageNode, Vec2, Option<Animation>) {
        let (image, playback) = match self {
            Self::Static(image) => (image, None),
            Self::Animated {
                first,
                delay,
                source,
            } => (first, Some((source, delay))),
        };
        let size = image.size_f32();
        let image = images.add(image);
        let animation =
            playback.map(|(source, delay)| Animation::new(source, image.clone(), delay, started));
        (
            ImageNode {
                image,
                rect: Some(Rect::from_corners(Vec2::ZERO, size)),
                ..default()
            },
            size,
            animation,
        )
    }

    pub fn animated(
        mut original: impl std::io::Read,
        format: ImageFormat,
        plays: Option<u32>,
    ) -> ImageResult<Self> {
        let mut bytes = Vec::new();
        original.read_to_end(&mut bytes)?;
        let source = Source {
            bytes: bytes.into(),
            format,
            plays,
        };
        let first = source.frames()?.next().ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, "动图没有可显示的帧。")
        })??;
        let delay = Duration::from(first.delay());
        let first = render_image(first.into_buffer().into());
        Ok(Self::Animated {
            first,
            delay,
            source,
        })
    }
}

pub(super) fn render_image(image: DynamicImage) -> Image {
    Image::from_dynamic(image, true, RenderAssetUsages::RENDER_WORLD)
}

#[derive(Component, Clone)]
pub(super) struct Animation {
    source: Source,
    first: Handle<Image>,
    first_delay: Duration,
    stream: Option<Stream>,
    next_at: Duration,
    paused: Option<Duration>,
    pub frame: usize,
    pub finished: bool,
    #[cfg(feature = "brp")]
    delays: Vec<f64>,
}

impl Animation {
    fn new(source: Source, first: Handle<Image>, first_delay: Duration, started: Duration) -> Self {
        Self {
            source,
            first,
            first_delay,
            stream: None,
            next_at: started + first_delay,
            paused: None,
            frame: 0,
            finished: false,
            #[cfg(feature = "brp")]
            delays: vec![first_delay.as_secs_f64()],
        }
    }

    pub fn restart(&self, started: Duration, image: &mut ImageNode) -> Self {
        image.image = self.first.clone();
        Self::new(
            self.source.clone(),
            self.first.clone(),
            self.first_delay,
            started,
        )
    }

    #[cfg(feature = "brp")]
    pub fn timing(&self) -> (Vec<f64>, Option<u32>) {
        (self.delays.clone(), self.source.plays)
    }
}

pub(super) fn advance(
    mut nodes: Query<(
        Entity,
        &mut Animation,
        &mut ImageNode,
        &ComputedNode,
        &UiGlobalTransform,
        &ComputedUiRenderTargetInfo,
        Option<&CalculatedClip>,
    )>,
    mut images: ResMut<Assets<Image>>,
    time: Res<Time<Real>>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    let now = time.elapsed();
    for (entity, mut animation, mut node, computed, transform, target, clip) in &mut nodes {
        if animation.finished {
            continue;
        }
        if !intersects_view(transform, computed.size(), target.physical_size(), clip) {
            animation.paused.get_or_insert(now);
            continue;
        }
        if let Some(paused) = animation.paused.take() {
            animation.next_at += now - paused;
        }
        let animation = &mut *animation;
        let stream = animation
            .stream
            .get_or_insert_with(|| animation.source.stream());
        redraw.write(RequestRedraw);
        if now < animation.next_at {
            continue;
        }
        let next = stream
            .lock()
            .unwrap_or_else(|_| panic!("Playback stream lock poisoned"))
            .try_recv();
        match next {
            Ok(Ok(frame)) => {
                #[cfg(feature = "brp")]
                if animation.delays.len() == frame.index {
                    animation.delays.push(frame.delay.as_secs_f64());
                }
                node.image = frame
                    .image
                    .map_or_else(|| animation.first.clone(), |image| images.add(image));
                animation.frame = frame.index;
                animation.next_at += frame.delay;
            }
            Err(TryRecvError::Empty) => {
                animation.next_at = now;
            }
            Err(TryRecvError::Disconnected) => {
                animation.finished = true;
                animation.stream = None;
            }
            Ok(Err(error)) => {
                tracing::error!(?entity,%error,"动图后续帧解码失败，停止播放");
                animation.finished = true;
                animation.stream = None;
            }
        }
    }
}
