use crate::{artifacts::MediaBlock, transcript};
use agentelier_bridge_connection::{Artifact, ArtifactMedia, ImageFormat, SessionStore};
use agentelier_ui_chat_session::Records;
use bevy::{
    asset::RenderAssetUsages,
    prelude::*,
    tasks::{IoTaskPool, Task, futures::check_ready},
    window::RequestRedraw,
};
use bevy_widgetry::scene::WidgetrySceneCommandsExt;
use std::{io::BufReader, sync::Arc};

#[derive(Component)]
pub(super) enum ImageLoad {
    Loading(Task<Result<Image, String>>),
    Ready,
    Failed,
}

pub(super) fn install(app: &mut App) {
    app.add_systems(
        Update,
        (start, finish).chain().after(transcript::show_progress),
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
            Ok(image) => {
                let size = image.size_f32();
                node.width = px(size.x);
                label_node.display = Display::None;
                let image = ImageNode {
                    image: images.add(image),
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
                commands.entity(entity).add_child(surface);
                *state = ImageLoad::Ready;
            }
            Err(error) => {
                label.0 = format!("图片无法显示：{error}");
                *state = ImageLoad::Failed;
            }
        }
    }
}

fn load(store: &SessionStore, artifact: &Artifact, format: ImageFormat) -> Result<Image, String> {
    let original = store
        .open_artifact(artifact.origin.session, artifact.id)
        .map_err(|error| error.to_string())?;
    let format = match format {
        ImageFormat::Jpeg => image::ImageFormat::Jpeg,
        ImageFormat::Png => image::ImageFormat::Png,
        ImageFormat::Webp => image::ImageFormat::WebP,
        ImageFormat::Gif => image::ImageFormat::Gif,
        ImageFormat::Bmp => image::ImageFormat::Bmp,
    };
    let image = image::ImageReader::with_format(BufReader::new(original), format)
        .decode()
        .map_err(|error| error.to_string())?;
    Ok(Image::from_dynamic(
        image,
        true,
        RenderAssetUsages::RENDER_WORLD,
    ))
}
