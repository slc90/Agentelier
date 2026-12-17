use crate::{artifacts::MediaBlock, transcript};
use agentelier_bridge_connection::{ArtifactMedia, SessionImage, SessionImageSource};
use agentelier_ui_chat_images::{DecodedImage, ImageEntry, ImagePlayback, decode, preview_click};
use agentelier_ui_chat_session::Records;
use bevy::{
    prelude::*,
    tasks::{IoTaskPool, Task, futures::check_ready},
    window::RequestRedraw,
};
use bevy_widgetry::scene::WidgetrySceneCommandsExt;
use std::{io::BufReader, sync::Arc};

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
        (start, finish)
            .chain()
            .after(transcript::show_progress)
            .before(ImagePlayback),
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
                decode(BufReader::new(
                    source.open(&store).map_err(|error| error.to_string())?,
                ))
            });
            commands.entity(entity).insert(ImageLoad::Loading(task));
        }
    }
}

fn finish(
    mut loading: Query<(
        Entity,
        &MediaBlock,
        &Children,
        &mut Node,
        &mut ImageLoad,
        Has<crate::artifacts::InlineSticker>,
    )>,
    mut labels: Query<(&mut Text, &mut Node), Without<ImageLoad>>,
    mut images: ResMut<Assets<Image>>,
    time: Res<Time<Real>>,
    mut commands: Commands,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    for (entity, block, children, mut node, mut state, inline) in &mut loading {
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
                let ratio = size.x / size.y;
                node.width = if inline {
                    percent(100.0 * ratio.min(1.0))
                } else if artifact.sticker {
                    px(size.x * (STICKER_MAX_EDGE / size.max_element()).min(1.0))
                } else {
                    px(size.x)
                };
                label_node.display = Display::None;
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
