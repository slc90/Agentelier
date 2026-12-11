use image::{Rgba, RgbaImage};
use schemars::JsonSchema;
use serde::Deserialize;

const MAX_STROKES: usize = 128;
const MAX_POINTS: usize = 8192;
const MARKUP_WIDTH: f32 = 0.012;
const MARKUP_COLOR: Rgba<u8> = Rgba([234, 53, 80, 220]);

#[derive(Clone, Copy, Debug, Default, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MarkupColor {
    #[default]
    Red,
    Amber,
    Green,
    Blue,
    White,
}

impl MarkupColor {
    pub const fn rgb(self) -> [u8; 3] {
        match self {
            Self::Red => [234, 53, 80],
            Self::Amber => [248, 190, 52],
            Self::Green => [48, 196, 135],
            Self::Blue => [84, 143, 248],
            Self::White => [246, 246, 246],
        }
    }
}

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

pub fn paint_markup(
    width: u32,
    height: u32,
    strokes: &[ImageStroke],
    colors: &[MarkupColor],
) -> RgbaImage {
    let mut canvas = RgbaImage::new(width, height);
    for (index, stroke) in strokes.iter().enumerate() {
        let [r, g, b] = colors.get(index).copied().unwrap_or_default().rgb();
        paint_strokes(
            &mut canvas,
            std::slice::from_ref(stroke),
            MARKUP_WIDTH,
            Rgba([r, g, b, 220]),
        );
    }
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

pub const MAX_IMAGE_COMMENTS: usize = 99;

#[derive(Clone, Debug, Deserialize, JsonSchema, PartialEq)]
pub struct ImageComment {
    pub point: ImagePoint,
    pub text: String,
}

pub(crate) fn validate_comments(comments: &[ImageComment]) -> Result<(), String> {
    if comments.is_empty() || comments.len() > MAX_IMAGE_COMMENTS {
        return Err(format!("请提供 1 到 {MAX_IMAGE_COMMENTS} 条位置评论。"));
    }
    if comments
        .iter()
        .any(|comment| !comment.point.valid() || comment.text.trim().is_empty())
    {
        return Err("每条位置评论都需要有效的图片坐标和文字。".into());
    }
    Ok(())
}

const DIGITS: [[u8; 5]; 10] = [
    [7, 5, 5, 5, 7],
    [2, 6, 2, 2, 7],
    [7, 1, 7, 4, 7],
    [7, 1, 7, 1, 7],
    [5, 5, 7, 1, 1],
    [7, 4, 7, 1, 7],
    [7, 4, 7, 5, 7],
    [7, 1, 2, 2, 2],
    [7, 5, 7, 5, 7],
    [7, 5, 7, 1, 7],
];

pub fn paint_comments(width: u32, height: u32, comments: &[ImageComment]) -> RgbaImage {
    let mut canvas = RgbaImage::new(width, height);
    let unit = ((width.min(height) as f32 * 0.003).round() as i32).max(1);
    let radius = unit * 6;
    let last_x = width.saturating_sub(1) as i32;
    let last_y = height.saturating_sub(1) as i32;
    let inset_x = radius.min(last_x / 2);
    let inset_y = radius.min(last_y / 2);
    for (index, comment) in comments.iter().enumerate() {
        let x = ((comment.point.x * last_x as f32).round() as i32).clamp(inset_x, last_x - inset_x);
        let y = ((comment.point.y * last_y as f32).round() as i32).clamp(inset_y, last_y - inset_y);
        disc(&mut canvas, x, y, radius, MARKUP_COLOR);
        let number = (index + 1).to_string();
        let left = x - (number.len() as i32 * 4 - 1) * unit / 2;
        let top = y - 5 * unit / 2;
        for (slot, digit) in number.bytes().enumerate() {
            for (row, bits) in DIGITS[usize::from(digit - b'0')].into_iter().enumerate() {
                for col in 0..3 {
                    if bits & (1 << (2 - col)) != 0 {
                        let start_x = left + (slot as i32 * 4 + col) * unit;
                        let start_y = top + row as i32 * unit;
                        for gy in start_y.max(0)..(start_y + unit).min(height as i32) {
                            for gx in start_x.max(0)..(start_x + unit).min(width as i32) {
                                canvas.put_pixel(gx as u32, gy as u32, Rgba([255, 255, 255, 255]));
                            }
                        }
                    }
                }
            }
        }
    }
    canvas
}

pub const MIN_ERASE_WIDTH: f32 = 0.012;
pub const MAX_ERASE_WIDTH: f32 = 0.140;
pub const DEFAULT_ERASE_WIDTH: f32 = 0.055;

pub(crate) fn paint_mask(
    width: u32,
    height: u32,
    strokes: &[ImageStroke],
    brush_widths: &[f32],
) -> RgbaImage {
    let mut canvas = RgbaImage::from_pixel(width, height, Rgba([255, 255, 255, 255]));
    paint_erase(&mut canvas, strokes, brush_widths, Rgba([0, 0, 0, 0]));
    canvas
}

pub fn paint_erase_preview(
    width: u32,
    height: u32,
    strokes: &[ImageStroke],
    brush_widths: &[f32],
) -> RgbaImage {
    let mut canvas = RgbaImage::new(width, height);
    paint_erase(
        &mut canvas,
        strokes,
        brush_widths,
        Rgba([74, 119, 241, 150]),
    );
    canvas
}

fn paint_erase(canvas: &mut RgbaImage, strokes: &[ImageStroke], widths: &[f32], color: Rgba<u8>) {
    for (index, stroke) in strokes.iter().enumerate() {
        let width = widths.get(index).copied().unwrap_or(DEFAULT_ERASE_WIDTH);
        paint_strokes(canvas, std::slice::from_ref(stroke), width, color);
    }
}
