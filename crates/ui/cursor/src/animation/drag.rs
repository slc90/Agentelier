use super::{COLUMNS, FRAME_SIDE, SPELL_CENTER};
use bevy::{
    asset::{AssetLoader, AssetPath, LoadContext, RenderAssetUsages, io::Reader},
    prelude::*,
};
use image::{ImageFormat, RgbaImage, imageops};
use std::{f32::consts::TAU, io};
use tiny_skia::{Color, FillRule, LineCap, Paint, PathBuilder, Pixmap, Stroke, Transform};

pub(super) const FRAMES: u32 = 16;
const PORTRAIT: u32 = 54;

#[derive(Clone, Copy, Default, serde::Deserialize, serde::Serialize)]
pub(crate) enum Grip {
    #[default]
    Ready,
    Holding,
}

impl Grip {
    pub(super) fn load(self, server: &AssetServer, path: &AssetPath<'static>) -> Handle<Image> {
        server
            .load_builder()
            .with_settings(move |grip: &mut Self| *grip = self)
            .load(path.clone())
    }
}

#[derive(TypePath)]
pub(crate) struct RingLoader;

impl AssetLoader for RingLoader {
    type Asset = Image;
    type Settings = Grip;
    type Error = io::Error;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        grip: &Grip,
        _: &mut LoadContext<'_>,
    ) -> io::Result<Image> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        let mut portrait = image::load_from_memory_with_format(&bytes, ImageFormat::Png)
            .map_err(io::Error::other)?
            .into_rgba8();
        // Downsample in premultiplied alpha so dark transparent edges cannot tint the hat.
        for pixel in portrait.pixels_mut() {
            let alpha = u16::from(pixel[3]);
            let full = u16::from(u8::MAX);
            for channel in &mut pixel.0[..3] {
                *channel = ((u16::from(*channel) * alpha + full / 2) / full) as u8;
            }
        }
        let portrait = imageops::thumbnail(&portrait, PORTRAIT, PORTRAIT);
        let mut atlas = RgbaImage::new(COLUMNS * FRAME_SIDE, FRAMES.div_ceil(COLUMNS) * FRAME_SIDE);
        for frame in 0..FRAMES {
            let phase = frame as f32 / FRAMES as f32 * TAU;
            let tile = tile(&portrait, *grip, phase);
            let origin = UVec2::new(frame % COLUMNS, frame / COLUMNS) * FRAME_SIDE;
            imageops::replace(&mut atlas, &tile, origin.x.into(), origin.y.into());
        }
        Ok(Image::from_dynamic(
            atlas.into(),
            true,
            RenderAssetUsages::MAIN_WORLD,
        ))
    }

    fn extensions(&self) -> &[&str] {
        &["ring.png"]
    }
}

fn tile(portrait: &RgbaImage, grip: Grip, phase: f32) -> RgbaImage {
    let mut canvas = Pixmap::new(FRAME_SIDE, FRAME_SIDE)
        .unwrap_or_else(|| panic!("Invalid cursor frame side {FRAME_SIDE}"));
    let pose = tiny_skia::PixmapRef::from_bytes(portrait, PORTRAIT, PORTRAIT)
        .unwrap_or_else(|| panic!("Missing cursor artwork pixels"));
    let (x, y, slack) = match grip {
        Grip::Ready => (7.0, 4.5 + 1.5 * phase.sin(), 11.0 + 2.0 * phase.cos()),
        Grip::Holding => (8.0, 7.0 + 0.5 * phase.cos(), 0.0),
    };
    let pin = Vec2::new(f32::from(SPELL_CENTER.0), f32::from(SPELL_CENTER.1)) + Vec2::splat(0.5);
    // Both poses share the ring's upper rim in the source artwork.
    let rim_anchor = Vec2::new(0.14, 0.56);
    let rim = Vec2::new(x, y) + rim_anchor * PORTRAIT as f32;
    let bend = pin.midpoint(rim) - Vec2::X * slack;
    let mut thread = PathBuilder::new();
    thread.move_to(pin.x, pin.y);
    thread.quad_to(bend.x, bend.y, rim.x, rim.y);
    let cord = thread
        .finish()
        .unwrap_or_else(|| panic!("Empty cursor cord"));
    let ink = Color::from_rgba8(71, 35, 87, 245);
    let gold = Color::from_rgba8(255, 190, 71, 255);
    let light = Color::from_rgba8(255, 252, 198, 255);
    let mut paint = Paint::default();
    for (width, color) in [(3.1, ink), (1.5, gold)] {
        paint.set_color(color);
        let stroke = Stroke {
            width,
            line_cap: LineCap::Round,
            ..default()
        };
        canvas.stroke_path(&cord, &paint, &stroke, Transform::identity(), None);
    }
    canvas.draw_pixmap(
        0,
        0,
        pose,
        &tiny_skia::PixmapPaint {
            quality: tiny_skia::FilterQuality::Bilinear,
            ..default()
        },
        Transform::from_translate(x, y),
        None,
    );
    let pulse = 0.55 * phase.sin();
    for (radius, color) in [(6.0 + pulse, ink), (4.7 + pulse, gold), (2.7, light)] {
        star(&mut canvas, pin, radius, color);
    }
    let travel = phase / TAU;
    let glint = pin.lerp(bend, travel).lerp(bend.lerp(rim, travel), travel);
    star(&mut canvas, glint, 2.8 * (phase * 0.5).sin(), light);
    RgbaImage::from_raw(FRAME_SIDE, FRAME_SIDE, canvas.take_demultiplied())
        .unwrap_or_else(|| panic!("Invalid cursor pixel count"))
}

fn star(canvas: &mut Pixmap, center: Vec2, radius: f32, color: Color) {
    if radius < 0.5 {
        return;
    }
    let mut path = PathBuilder::new();
    path.move_to(0.0, -radius);
    for end in [Vec2::X, Vec2::Y, Vec2::NEG_X, Vec2::NEG_Y] {
        path.quad_to(0.0, 0.0, end.x * radius, end.y * radius);
    }
    path.close();
    let path = path
        .finish()
        .unwrap_or_else(|| panic!("Empty cursor sparkle"));
    let mut paint = Paint::default();
    paint.set_color(color);
    canvas.fill_path(
        &path,
        &paint,
        FillRule::Winding,
        Transform::from_translate(center.x, center.y),
        None,
    );
}
