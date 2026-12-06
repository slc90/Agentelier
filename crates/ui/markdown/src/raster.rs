use bevy::{
    asset::RenderAssetUsages,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};
use resvg::{tiny_skia, usvg};

const MAX_EDGE: f32 = 4096.0;
const MAX_PIXELS: f32 = 4_000_000.0;

pub(super) fn svg(source: &str) -> Option<Image> {
    let tree = usvg::Tree::from_str(source, &usvg::Options::default()).ok()?;
    let size = Vec2::new(tree.size().width(), tree.size().height());
    let scale = 2.0_f32
        .min(MAX_EDGE / size.max_element())
        .min((MAX_PIXELS / (size.x * size.y)).sqrt());
    let width = (size.x * scale).ceil() as u32;
    let height = (size.y * scale).ceil() as u32;
    let mut pixmap = tiny_skia::Pixmap::new(width, height)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let bytes = pixmap
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let pixel = pixel.demultiply();
            [pixel.red(), pixel.green(), pixel.blue(), pixel.alpha()]
        })
        .collect();
    Some(Image::new(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        bytes,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    ))
}
