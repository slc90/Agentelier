use super::{AudioCard, TIMELINE, WAVEFORM, Waveform};
use bevy::{
    asset::RenderAssetUsages,
    image::ImageSampler,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
    ui::widget::NodeImageMode,
    window::RequestRedraw,
};

pub(super) const PEAK_COUNT: usize = 1024;
const HEIGHT: f32 = 26.0;
const MAX_TEXTURE_WIDTH: u32 = 2048;
const PIXELS_PER_KNOT: usize = 3;
const UNPLAYED: Color = Color::srgb_u8(0x8A, 0xAC, 0x9E);
const PLAYED: Color = Color::srgb_u8(0x24, 0x57, 0x44);

#[derive(Component, Default)]
pub(super) struct WaveformView {
    texture_size: Option<UVec2>,
}

pub(super) fn scene() -> impl Scene {
    bsn! {
        Name("ChatArtifactWaveform") Pickable::IGNORE
        template(|_| Ok(WaveformView::default()))
        Node { height: px(HEIGHT), min_width: px(0), flex_grow: 1.0 }
        Children [
            @surface(UNPLAYED, percent(100))--
            Pickable::IGNORE
            Node { position_type: PositionType::Absolute, left: px(0), top: px(0), width: percent(0),
                height: percent(100), overflow: Overflow::clip() }
            Children [@surface(PLAYED, px(0))]
        ]
    }
}

fn surface(color: Color, width: Val) -> impl Scene {
    bsn! {
        Pickable::IGNORE
        ImageNode { color, image_mode: NodeImageMode::Stretch }
        Node { position_type: PositionType::Absolute, left: px(0), top: px(0), width, height: percent(100) }
    }
}

pub(super) fn normalize(mut peaks: Vec<f32>) -> Vec<f32> {
    let max = peaks.iter().copied().fold(0.0, f32::max);
    if max > 0.0 {
        for peak in &mut peaks {
            *peak /= max;
        }
    }
    peaks
}

pub(super) fn render(
    cards: Query<(&AudioCard, &Children)>,
    children: Query<&Children>,
    mut views: Query<(&ComputedNode, &mut WaveformView, &Children)>,
    mut nodes: Query<&mut Node>,
    mut surfaces: Query<&mut ImageNode>,
    mut images: ResMut<Assets<Image>>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    for (card, parts) in &cards {
        let Waveform::Ready(peaks) = &card.waveform else {
            continue;
        };
        let timeline = children
            .get(parts[TIMELINE])
            .unwrap_or_else(|error| panic!("Missing audio timeline: {error}"));
        let (layout, mut view, layers) = views
            .get_mut(timeline[WAVEFORM])
            .unwrap_or_else(|error| panic!("Missing waveform view: {error}"));
        let pixels = layout.size().round().as_uvec2();
        if pixels.x == 0 || pixels.y == 0 {
            continue;
        }

        let clip = layers[1];
        let played_surface = children
            .get(clip)
            .unwrap_or_else(|error| panic!("Missing played waveform layer: {error}"))[0];
        let size = UVec2::new(pixels.x.min(MAX_TEXTURE_WIDTH), pixels.y);
        if view.texture_size != Some(size) {
            let texture = images.add(rasterize(peaks, size));
            for entity in [layers[0], played_surface] {
                surfaces
                    .get_mut(entity)
                    .unwrap_or_else(|error| panic!("Missing waveform image: {error}"))
                    .image = texture.clone();
            }
            view.texture_size = Some(size);
            redraw.write(RequestRedraw);
        }

        let full_width = px(layout.size().x * layout.inverse_scale_factor());
        let fraction =
            card.playback.position(card.duration).as_secs_f64() / card.duration.as_secs_f64();
        for (entity, width) in [
            (clip, percent(fraction as f32 * 100.0)),
            (played_surface, full_width),
        ] {
            if nodes
                .get_mut(entity)
                .unwrap_or_else(|error| panic!("Missing waveform layout: {error}"))
                .map_unchanged(|node| &mut node.width)
                .set_if_neq(width)
            {
                redraw.write(RequestRedraw);
            }
        }
    }
}

fn rasterize(peaks: &[f32], size: UVec2) -> Image {
    let width = size.x as usize;
    let count = width.div_ceil(PIXELS_PER_KNOT).min(peaks.len());
    let envelope: Vec<_> = (0..count)
        .map(|index| {
            let start = index * peaks.len() / count;
            let end = (index + 1) * peaks.len() / count;
            peaks[start..end].iter().copied().fold(0.0, f32::max)
        })
        .collect();
    let center = size.y as f32 / 2.0;
    let half_heights: Vec<_> = (0..width)
        .map(|x| {
            let sample = x as f32 * (count - 1) as f32 / (width - 1).max(1) as f32;
            let left = sample as usize;
            let right = (left + 1).min(count - 1);
            let t = sample.fract();
            let blend = t * t * (3.0 - 2.0 * t);
            let peak = envelope[left] + blend * (envelope[right] - envelope[left]);
            (peak * center).max(0.5)
        })
        .collect();

    let mut bytes = Vec::with_capacity(width * size.y as usize * 4);
    for y in 0..size.y {
        let row = y as f32;
        for &half_height in &half_heights {
            let top = row.max(center - half_height);
            let bottom = (row + 1.0).min(center + half_height);
            let alpha = ((bottom - top).max(0.0) * 255.0).round() as u8;
            bytes.extend_from_slice(&[255, 255, 255, alpha]);
        }
    }

    let mut image = Image::new(
        Extent3d {
            width: size.x,
            height: size.y,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        bytes,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::linear();
    image
}
