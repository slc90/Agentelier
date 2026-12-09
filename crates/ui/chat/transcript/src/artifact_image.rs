use crate::{
    artifact_animation::{self, Animation, DecodedImage, render_image},
    artifacts::MediaBlock,
    transcript,
};
use agentelier_bridge_connection::{Artifact, ArtifactMedia, ImageFormat, SessionStore};
use agentelier_ui_chat_session::Records;
use bevy::{
    prelude::*,
    tasks::{IoTaskPool, Task, futures::check_ready},
    window::RequestRedraw,
};
use bevy_widgetry::scene::WidgetrySceneCommandsExt;
use image::{
    AnimationDecoder, ImageReader,
    codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder},
};
use std::{
    io::{BufReader, Seek},
    sync::Arc,
};

#[derive(Component)]
pub(super) enum ImageLoad {
    Loading(Task<Result<DecodedImage, String>>),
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
            && let ArtifactMedia::Image { format } = artifact.media
        {
            let artifact = artifact.clone();
            let store = Arc::clone(records.sessions());
            let task = IoTaskPool::get().spawn(async move { load(&store, &artifact, format) });
            commands.entity(entity).insert(ImageLoad::Loading(task));
        }
    }
}

fn finish(
    mut loading: Query<(Entity, &Children, &mut Node, &mut ImageLoad)>,
    mut labels: Query<(&mut Text, &mut Node), Without<ImageLoad>>,
    mut images: ResMut<Assets<Image>>,
    time: Res<Time<Real>>,
    mut commands: Commands,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    for (entity, children, mut node, mut state) in &mut loading {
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
            Ok(decoded) => {
                let (image, size, animation) = match decoded {
                    DecodedImage::Static(image) => {
                        let size = image.size_f32();
                        (images.add(image), size, None)
                    }
                    DecodedImage::Animated { frames, plays } => {
                        let size = frames[0].0.size_f32();
                        let frames: Vec<_> = frames
                            .into_iter()
                            .map(|(frame, end)| (images.add(frame), end))
                            .collect();
                        (
                            frames[0].0.clone(),
                            size,
                            Some(Animation::new(frames, plays, time.elapsed())),
                        )
                    }
                };
                node.width = px(size.x);
                label_node.display = Display::None;
                let image = ImageNode {
                    image,
                    rect: Some(Rect::from_corners(Vec2::ZERO, size)),
                    ..default()
                };
                let ratio = size.x / size.y;
                let surface = commands
                    .spawn_scene_with_error_handler(bsn! {
                        Name("ChatArtifactImageSurface") Pickable::IGNORE
                        Node { width: percent(100), aspect_ratio: {Some(ratio)}, flex_shrink: 0.0 }
                        template(move |_| Ok(image.clone()))
                    })
                    .id();
                commands.entity(entity).insert_children(1, &[surface]);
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

fn load(
    store: &SessionStore,
    artifact: &Artifact,
    format: ImageFormat,
) -> Result<DecodedImage, String> {
    let original = store
        .open_artifact(artifact.origin.session, artifact.id)
        .map_err(|error| error.to_string())?;
    let mut original = BufReader::new(original);
    let format = match format {
        ImageFormat::Jpeg => image::ImageFormat::Jpeg,
        ImageFormat::Png => {
            let control = png::Decoder::new(&mut original)
                .read_info()
                .map_err(decode_error)?
                .info()
                .animation_control()
                .copied();
            original.rewind().map_err(decode_error)?;
            if let Some(control) = control {
                let decoder = PngDecoder::new(original)
                    .map_err(decode_error)?
                    .apng()
                    .map_err(decode_error)?;
                let plays = (control.num_plays != 0).then_some(control.num_plays);
                return DecodedImage::from_frames(decoder.into_frames(), plays)
                    .map_err(decode_error);
            }
            image::ImageFormat::Png
        }
        ImageFormat::Webp => {
            let loops = {
                let decoder = image_webp::WebPDecoder::new(&mut original).map_err(decode_error)?;
                decoder.is_animated().then(|| decoder.loop_count())
            };
            original.rewind().map_err(decode_error)?;
            if let Some(loops) = loops {
                let plays = match loops {
                    image_webp::LoopCount::Forever => None,
                    image_webp::LoopCount::Times(count) => Some(u32::from(count.get())),
                };
                let decoder = WebPDecoder::new(original).map_err(decode_error)?;
                return DecodedImage::from_frames(decoder.into_frames(), plays)
                    .map_err(decode_error);
            }
            image::ImageFormat::WebP
        }
        ImageFormat::Gif => {
            let repeat = gif::DecodeOptions::new()
                .read_info(&mut original)
                .map_err(decode_error)?
                .repeat();
            original.rewind().map_err(decode_error)?;
            let plays = match repeat {
                gif::Repeat::Infinite => None,
                gif::Repeat::Finite(repetitions) => Some(u32::from(repetitions) + 1),
            };
            let decoder = GifDecoder::new(original).map_err(decode_error)?;
            return DecodedImage::from_frames(decoder.into_frames(), plays).map_err(decode_error);
        }
        ImageFormat::Bmp => image::ImageFormat::Bmp,
    };
    let image = ImageReader::with_format(original, format)
        .decode()
        .map_err(decode_error)?;
    Ok(DecodedImage::Static(render_image(image)))
}

fn decode_error(error: impl std::fmt::Display) -> String {
    error.to_string()
}
