use image::{Rgba, RgbaImage};
use schemars::JsonSchema;
use serde::Deserialize;

const MAX_STROKES: usize = 128;
const MAX_POINTS: usize = 8192;
const MARKUP_WIDTH: f32 = 0.012;
const MARKUP_COLOR: Rgba<u8> = Rgba([234, 53, 80, 220]);

#[derive(Clone, Copy, Debug, Deserialize, JsonSchema, PartialEq)]
pub struct ImagePoint {
    pub x: f32,
    pub y: f32,
}

pub type ImageStroke = Vec<ImagePoint>;

impl ImagePoint {
    pub(crate) fn valid(self) -> bool {
        (0.0..=1.0).contains(&self.x) && (0.0..=1.0).contains(&self.y)
    }
}

pub(crate) fn validate_strokes(strokes: &[ImageStroke]) -> Result<(), String> {
    if strokes.is_empty() || strokes.len() > MAX_STROKES || strokes.iter().any(Vec::is_empty) {
        return Err(format!("请保留 1 到 {MAX_STROKES} 笔有效画像选区。"));
    }
    if strokes.iter().map(Vec::len).sum::<usize>() > MAX_POINTS
        || !strokes.iter().flatten().copied().all(ImagePoint::valid)
    {
        return Err("画像选区超出图片边界或包含过多坐标。".into());
    }
    Ok(())
}

pub fn paint_markup(width: u32, height: u32, strokes: &[ImageStroke]) -> RgbaImage {
    let mut canvas = RgbaImage::new(width, height);
    paint_strokes(&mut canvas, strokes, MARKUP_WIDTH, MARKUP_COLOR);
    canvas
}

pub(super) fn paint_strokes(
    canvas: &mut RgbaImage,
    strokes: &[ImageStroke],
    width: f32,
    color: Rgba<u8>,
) {
    let radius = ((canvas.width().min(canvas.height()) as f32 * width * 0.5).round() as i32).max(1);
    for stroke in strokes {
        let mut previous = None;
        for point in stroke {
            let xy = (
                (point.x * canvas.width().saturating_sub(1) as f32).round() as i32,
                (point.y * canvas.height().saturating_sub(1) as f32).round() as i32,
            );
            if let Some((x, y)) = previous {
                let (dx, dy): (i32, i32) = (xy.0 - x, xy.1 - y);
                let steps = dx.abs().max(dy.abs());
                for step in 1..steps {
                    disc(
                        canvas,
                        x + dx * step / steps,
                        y + dy * step / steps,
                        radius,
                        color,
                    );
                }
            }
            disc(canvas, xy.0, xy.1, radius, color);
            previous = Some(xy);
        }
    }
}

fn disc(canvas: &mut RgbaImage, x: i32, y: i32, radius: i32, color: Rgba<u8>) {
    for row in (y - radius).max(0)..=(y + radius).min(canvas.height() as i32 - 1) {
        for column in (x - radius).max(0)..=(x + radius).min(canvas.width() as i32 - 1) {
            if (row - y).pow(2) + (column - x).pow(2) <= radius.pow(2) {
                canvas.put_pixel(column as u32, row as u32, color);
            }
        }
    }
}
