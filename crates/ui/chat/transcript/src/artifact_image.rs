use crate::{
    artifact_animation::{self, DecodedImage, render_image},
    artifacts::MediaBlock,
    image_window::{ImageEntry, preview_click},
    transcript,
};
use agentelier_bridge_connection::{ArtifactMedia, SessionImage, SessionImageSource};
use agentelier_ui_chat_session::Records;
use bevy::{
    prelude::*,
    tasks::{IoTaskPool, Task, futures::check_ready},
    window::RequestRedraw,
};
use bevy_widgetry::scene::WidgetrySceneCommandsExt;
use image::{ImageDecoder, ImageReader};
use std::{
    io::{BufRead, BufReader, Seek},
    sync::Arc,
};

const STICKER_MAX_EDGE: f32 = 160.0;

#[derive(Component)]
pub(super) enum ImageLoad {
    Loading(Task<Result<(image::ImageFormat, DecodedImage), String>>),
    Ready,
    Failed,
}

pub(super) fn install(app: &mut App) {
    app.add_systems(
        Update,
        (start, finish, artifact_animation::advance)
            .chain()
            .after(transcript::show_progress),
    );
}

fn start(
    added: Query<(Entity, &MediaBlock), Added<MediaBlock>>,
    records: Res<Records>,
    mut commands: Commands,
) {
    for (entity, block) in &added {
        if let Some(artifact) = &block.0
            && matches!(artifact.media, ArtifactMedia::Image { .. })
        {
            let source = SessionImage {
                session: artifact.origin.session,
                source: SessionImageSource::Artifact { id: artifact.id },
            };
            let store = Arc::clone(records.sessions());
            let task = IoTaskPool::get().spawn(async move {
                decode(BufReader::new(source.open(&store).map_err(decode_error)?))
            });
            commands.entity(entity).insert(ImageLoad::Loading(task));
        }
    }
}

fn finish(
    mut loading: Query<(Entity, &MediaBlock, &Children, &mut Node, &mut ImageLoad)>,
    mut labels: Query<(&mut Text, &mut Node), Without<ImageLoad>>,
    mut images: ResMut<Assets<Image>>,
    time: Res<Time<Real>>,
    mut commands: Commands,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    for (entity, block, children, mut node, mut state) in &mut loading {
        let ImageLoad::Loading(task) = &mut *state else {
            continue;
        };
        redraw.write(RequestRedraw);
        let Some(result) = check_ready(task) else {
            continue;
        };
        let (mut label, mut label_node) = labels
            .get_mut(children[0])
            .unwrap_or_else(|error| panic!("Missing artifact image status: {error}"));
        match result {
            Ok((format, decoded)) => {
                let (image, size, animation) = decoded.mount(&mut images, time.elapsed());
                let artifact = block
                    .0
                    .as_ref()
                    .unwrap_or_else(|| panic!("Loaded a missing image artifact"));
                node.width = if artifact.sticker {
                    px(size.x * (STICKER_MAX_EDGE / size.max_element()).min(1.0))
                } else {
                    px(size.x)
                };
                label_node.display = Display::None;
                let ratio = size.x / size.y;
                let surface = commands
                    .spawn_scene_with_error_handler(bsn! {
                        Name("ChatArtifactImageSurface") Pickable::IGNORE
                        Node { width: percent(100), aspect_ratio: {Some(ratio)}, flex_shrink: 0.0 }
                        template(move |_| Ok(image.clone()))
                    })
                    .id();
                commands.entity(entity).insert_children(1, &[surface]);
                commands
                    .entity(entity)
                    .insert(ImageEntry {
                        source: SessionImage {
                            session: artifact.origin.session,
                            source: SessionImageSource::Artifact { id: artifact.id },
                        },
                        surface,
                        animated: animation.is_some(),
                        format,
                    })
                    .observe(preview_click);
                if let Some(animation) = animation {
                    commands.entity(surface).insert(animation);
                }
                *state = ImageLoad::Ready;
            }
            Err(error) => {
                label.0 = format!("图片无法显示：{error}");
                *state = ImageLoad::Failed;
            }
        }
    }
}

pub(super) fn decode(
    mut original: impl BufRead + Seek,
) -> Result<(image::ImageFormat, DecodedImage), String> {
    let format =
        image::guess_format(original.fill_buf().map_err(decode_error)?).map_err(decode_error)?;
    let decoded = decode_image(original, format)?;
    Ok((format, decoded))
}

fn decode_image(
    mut original: impl BufRead + Seek,
    format: image::ImageFormat,
) -> Result<DecodedImage, String> {
    let format = match format {
        image::ImageFormat::Jpeg => image::ImageFormat::Jpeg,
        image::ImageFormat::Png => {
            let control = png::Decoder::new(&mut original)
                .read_info()
                .map_err(decode_error)?
                .info()
                .animation_control()
                .copied();
            original.rewind().map_err(decode_error)?;
            if let Some(control) = control
                && control.num_frames > 1
            {
                let plays = (control.num_plays != 0).then_some(control.num_plays);
                return DecodedImage::animated(original, format, plays).map_err(decode_error);
            }
            image::ImageFormat::Png
        }
        image::ImageFormat::WebP => {
            let loops = {
                let decoder = image_webp::WebPDecoder::new(&mut original).map_err(decode_error)?;
                (decoder.is_animated() && decoder.num_frames() > 1).then(|| decoder.loop_count())
            };
            original.rewind().map_err(decode_error)?;
            if let Some(loops) = loops {
                let plays = match loops {
                    image_webp::LoopCount::Forever => None,
                    image_webp::LoopCount::Times(count) => Some(u32::from(count.get())),
                };
                return DecodedImage::animated(original, format, plays).map_err(decode_error);
            }
            image::ImageFormat::WebP
        }
        image::ImageFormat::Gif => {
            let (repeat, animated) = {
                let mut options = gif::DecodeOptions::new();
                options.skip_frame_decoding(true);
                let mut reader = options.read_info(&mut original).map_err(decode_error)?;
                let animated = reader.read_next_frame().map_err(decode_error)?.is_some()
                    && reader.next_frame_info().map_err(decode_error)?.is_some();
                (reader.repeat(), animated)
            };
            original.rewind().map_err(decode_error)?;
            if animated {
                let plays = match repeat {
                    gif::Repeat::Infinite => None,
                    gif::Repeat::Finite(repetitions) => Some(u32::from(repetitions) + 1),
                };
                return DecodedImage::animated(original, format, plays).map_err(decode_error);
            }
            image::ImageFormat::Gif
        }
        image::ImageFormat::Bmp => image::ImageFormat::Bmp,
        _ => return Err("不支持的图片格式。".into()),
    };
    decode_static(original, format).map(|image| DecodedImage::Static(render_image(image)))
}

pub(super) fn decode_static(
    original: impl BufRead + Seek,
    format: image::ImageFormat,
) -> Result<image::DynamicImage, String> {
    const MAX_IMAGE_EDGE: u32 = 8192;
    const MAX_DECODE_BYTES: u64 = 128 * 1024 * 1024;
    let mut reader = ImageReader::with_format(original, format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_EDGE);
    limits.max_image_height = Some(MAX_IMAGE_EDGE);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(decode_error)?;
    let orientation = decoder.orientation().map_err(decode_error)?;
    let mut image = image::DynamicImage::from_decoder(decoder).map_err(decode_error)?;
    image.apply_orientation(orientation);
    Ok(image)
}

fn decode_error(error: impl std::fmt::Display) -> String {
    error.to_string()
}
