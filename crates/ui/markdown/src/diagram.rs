use bevy::{
    asset::RenderAssetUsages,
    prelude::*,
    tasks::{AsyncComputeTaskPool, Task, futures::check_ready},
    ui::widget::NodeImageMode,
    window::RequestRedraw,
};
use bevy_widgetry::scene::WidgetrySceneCommandsExt;
use merman::{OperationControl, PngRequest, RenderOutput, RenderRequest, Renderer};
use std::time::Duration;

const RENDER_DEADLINE: Duration = Duration::from_secs(4);

#[derive(Component)]
struct DiagramTask(Task<Option<Image>>);

pub(super) fn install(app: &mut App) {
    app.add_systems(Update, render_finished);
}

pub(super) fn scene(source: String, font: &Handle<Font>) -> impl Scene + use<> {
    let fallback = crate::view::literal(source.clone(), font);
    bsn! {
        Name("MarkdownMermaid")
        Node { width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column }
        Children [@{fallback}]
        template(move |_| {
            let source = source.clone();
            Ok(DiagramTask(AsyncComputeTaskPool::get().spawn(async move { render(&source) })))
        })
    }
}

fn render(source: &str) -> Option<Image> {
    let control = OperationControl::new().with_deadline(RENDER_DEADLINE);
    let request = RenderRequest::png(source, control, PngRequest::default());
    let RenderOutput::Png(Some(output)) = Renderer::new().render(request).ok()? else {
        return None;
    };
    let decoded =
        image::load_from_memory_with_format(output.bytes(), image::ImageFormat::Png).ok()?;
    Some(Image::from_dynamic(
        decoded,
        true,
        RenderAssetUsages::RENDER_WORLD,
    ))
}

fn render_finished(
    mut diagrams: Query<(Entity, &Children, &mut DiagramTask)>,
    mut images: ResMut<Assets<Image>>,
    mut commands: Commands,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    for (entity, children, mut task) in &mut diagrams {
        redraw.write(RequestRedraw);
        let Some(result) = check_ready(&mut task.0) else {
            continue;
        };
        commands.entity(entity).remove::<DiagramTask>();
        if let Some(image) = result {
            let size = image.size_f32();
            let ratio = size.x / size.y;
            let handle = images.add(image);
            commands.entity(children[0]).despawn();
            commands.spawn_scene_with_error_handler(bsn! {
                ChildOf(entity)
                Name("MarkdownMermaidImage")
                Node { width: px(size.x), max_width: percent(100), aspect_ratio: {Some(ratio)} }
                ImageNode { image: handle, image_mode: NodeImageMode::Stretch }
            });
        }
    }
}
