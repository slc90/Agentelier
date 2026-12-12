use crate::{artifact_animation::render_image, image_window::preview_click};
use agentelier_ui_chat_session::ScreenshotThumbnail;
use base64::{Engine, engine::general_purpose::STANDARD};
use bevy::{
    prelude::*,
    tasks::{AsyncComputeTaskPool, Task, futures::check_ready},
    window::RequestRedraw,
};
use std::sync::Arc;

#[derive(Component)]
struct Loading(Task<Image>);

pub(super) fn install(app: &mut App) {
    app.add_systems(Update, (load, mount).chain());
}

fn load(
    added: Query<(Entity, &ScreenshotThumbnail), Added<ScreenshotThumbnail>>,
    mut commands: Commands,
) {
    for (entity, thumbnail) in &added {
        let source = Arc::clone(&thumbnail.0.png_base64);
        let id = thumbnail.0.id;
        let task = AsyncComputeTaskPool::get().spawn(async move {
            let bytes = STANDARD
                .decode(source.as_bytes())
                .unwrap_or_else(|error| panic!("Invalid screenshot encoding {id}: {error}"));
            let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
                .unwrap_or_else(|error| panic!("Invalid saved screenshot {id}: {error}"));
            render_image(image)
        });
        commands
            .entity(entity)
            .insert(Loading(task))
            .observe(preview_click);
        #[cfg(feature = "brp")]
        commands
            .entity(entity)
            .insert(agentelier_ui_runtime::brp::BrpEntity::new(
                "chat",
                format!("screenshot/{id}"),
            ));
    }
}

fn mount(
    mut entries: Query<(Entity, &mut Loading)>,
    mut images: ResMut<Assets<Image>>,
    mut commands: Commands,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    for (entity, mut loading) in &mut entries {
        redraw.write(RequestRedraw);
        if let Some(image) = check_ready(&mut loading.0) {
            let size = image.size_f32();
            commands
                .entity(entity)
                .remove::<Loading>()
                .insert(ImageNode {
                    image: images.add(image),
                    rect: Some(Rect::from_corners(Vec2::ZERO, size)),
                    ..default()
                });
        }
    }
}
