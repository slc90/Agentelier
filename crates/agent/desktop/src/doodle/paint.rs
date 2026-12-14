use super::{
    Ink, Shape, invalid,
    native::{self, Label},
};
use crate::{Bounds, DesktopResult};
use std::{
    cell::OnceCell,
    f32::consts::{FRAC_PI_2, TAU},
};
use tiny_skia::{
    BlendMode, Color, ColorU8, FillRule, FilterQuality, LineCap, LineJoin, Paint, Path,
    PathBuilder, Pattern, Pixmap, PixmapMut, Point, SpreadMode, Stroke, StrokeDash, Transform,
};

const CORNER: f32 = 13.;
const PADDING: f32 = 9.;
const RIPPLE_RADIUS: f32 = 44.;
const LABEL_INSET: f32 = 10.;
const MAX_POINTS: usize = 256;
const MAX_LABEL: usize = 48;
const MAX_COORD: i32 = 100_000;

pub(super) struct Art {
    pub bounds: Bounds,
    scale: f32,
    texture: OnceCell<Pixmap>,
    padding: f32,
    ink: Ink,
    content: Content,
}

enum Content {
    Stroke(Path),
    Wash,
    Spotlight,
    Ripple,
    Label(Label),
}

impl Shape {
    pub(super) fn extent(&self) -> DesktopResult<Bounds> {
        fn area([x, y, w, h]: [i32; 4]) -> DesktopResult<Bounds> {
            if w <= 0 || h <= 0 {
                return Err(invalid("Width and height must be positive."));
            }
            Ok(Bounds {
                left: x,
                top: y,
                right: x.saturating_add(w),
                bottom: y.saturating_add(h),
            })
        }
        let bounds = match self {
            Self::Rect(r) | Self::Highlight(r) | Self::Spotlight(r) => area(*r)?,
            Self::Circle([x, y, r]) => {
                if !(1..=MAX_COORD).contains(r) {
                    return Err(invalid("Use a positive circle radius."));
                }
                area([x.saturating_sub(*r), y.saturating_sub(*r), 2 * r, 2 * r])?
            }
            Self::Arrow([x, y, u, v]) => endpoints(&[[*x, *y], [*u, *v]])?,
            Self::Line(points) => endpoints(points)?,
            Self::Text { at: [x, y], value } => {
                if value.trim().is_empty()
                    || value.chars().count() > MAX_LABEL
                    || value.chars().any(char::is_control)
                {
                    return Err(invalid(format!(
                        "Use a single line of 1 to {MAX_LABEL} printable characters."
                    )));
                }
                area([*x, *y, 1, 1])?
            }
            Self::Ripple([x, y]) => area([*x, *y, 1, 1])?,
        };
        if [bounds.left, bounds.top, bounds.right, bounds.bottom]
            .iter()
            .any(|n| n.unsigned_abs() > MAX_COORD as u32)
        {
            return Err(invalid("Doodle coordinates are too large."));
        }
        Ok(bounds)
    }
}

fn endpoints(points: &[[i32; 2]]) -> DesktopResult<Bounds> {
    if !(2..=MAX_POINTS).contains(&points.len()) {
        return Err(invalid(format!("Use 2 to {MAX_POINTS} points.")));
    }
    let [x, y] = points[0];
    let mut bounds = Bounds {
        left: x,
        top: y,
        right: x,
        bottom: y,
    };
    for &[u, v] in points {
        bounds.left = bounds.left.min(u);
        bounds.right = bounds.right.max(u);
        bounds.top = bounds.top.min(v);
        bounds.bottom = bounds.bottom.max(v);
    }
    if bounds.left == bounds.right && bounds.top == bounds.bottom {
        return Err(invalid("Use at least two distinct points."));
    }
    const MAX_TRAVEL: f64 = 65_536.;
    let travel: f64 = points
        .windows(2)
        .map(|pair| {
            let [x, y] = pair[0].map(f64::from);
            let [u, v] = pair[1].map(f64::from);
            (x - u).hypot(y - v)
        })
        .sum();
    if travel > MAX_TRAVEL {
        return Err(invalid("Split the line into shorter strokes."));
    }
    bounds.right = bounds.right.saturating_add(1);
    bounds.bottom = bounds.bottom.saturating_add(1);
    Ok(bounds)
}

impl Art {
    pub fn prepare(
        shape: Shape,
        color: Option<Ink>,
        mut bounds: Bounds,
        scale: f32,
    ) -> DesktopResult<Self> {
        let ink = color.unwrap_or(match shape {
            Shape::Highlight(_) => Ink::Gold,
            Shape::Arrow(_) | Shape::Ripple(_) => Ink::Mint,
            Shape::Text { .. } | Shape::Line(_) => Ink::Violet,
            _ => Ink::Rose,
        });
        let mut padding = PADDING;
        let content = match shape {
            Shape::Rect([_, _, w, h]) => Content::Stroke(brush(
                &round_box(0., 0., w as f32, h as f32, CORNER * scale),
                scale,
            )),
            Shape::Circle([_, _, r]) => {
                const STEPS: usize = 128;
                let r = r as f32;
                let points: Vec<_> = (0..=STEPS)
                    .map(|i| {
                        let a = TAU * i as f32 / STEPS as f32 - FRAC_PI_2;
                        Point::from_xy(r + r * a.cos(), r + r * a.sin())
                    })
                    .collect();
                Content::Stroke(brush(&points, scale))
            }
            Shape::Line(points) => {
                let path: Vec<_> = points
                    .into_iter()
                    .map(|[x, y]| Point::from_xy((x - bounds.left) as f32, (y - bounds.top) as f32))
                    .collect();
                Content::Stroke(brush(&path, scale))
            }
            Shape::Arrow([x, y, u, v]) => {
                const HEAD: f32 = 19.;
                padding += HEAD;
                let start = Point::from_xy((x - bounds.left) as f32, (y - bounds.top) as f32);
                let tip = Point::from_xy((u - bounds.left) as f32, (v - bounds.top) as f32);
                let mut axis = start - tip;
                axis.scale((HEAD * scale / axis.length()).min(0.42));
                let wing = Point::from_xy(-axis.y * 0.55, axis.x * 0.55);
                Content::Stroke(brush(
                    &[start, tip, tip + axis + wing, tip, tip + axis - wing],
                    scale,
                ))
            }
            Shape::Highlight(_) => Content::Wash,
            Shape::Spotlight(_) => Content::Spotlight,
            Shape::Ripple(_) => {
                padding += RIPPLE_RADIUS;
                Content::Ripple
            }
            Shape::Text { value, .. } => {
                let label = native::label(&value, scale)?;
                let inset = (LABEL_INSET * scale).round() as i32;
                bounds.right = bounds.left + label.width + 3 * inset;
                bounds.bottom = bounds.top + label.height + 2 * inset;
                Content::Label(label)
            }
        };
        let padding = (scale * padding).ceil();
        if !matches!(content, Content::Spotlight) {
            let pad = padding as i32;
            bounds.left -= pad;
            bounds.top -= pad;
            bounds.right += pad;
            bounds.bottom += pad;
        }
        Ok(Self {
            bounds,
            scale,
            texture: OnceCell::new(),
            content,
            ink,
            padding,
        })
    }

    pub fn spotlight(&self) -> bool {
        matches!(self.content, Content::Spotlight)
    }

    pub fn animated(&self, drawing: bool) -> bool {
        matches!(self.content, Content::Ripple)
            || (drawing && matches!(self.content, Content::Stroke(_) | Content::Wash))
    }

    fn watercolor(&self, opacity: f32) -> Paint<'_> {
        // Keep the pigment grain fixed in stroke space throughout the reveal.
        let texture = self.texture.get_or_init(|| {
            const TILE: u32 = 96;
            let [r, g, b] = self.ink.rgb();
            let mut image =
                Pixmap::new(TILE, TILE).unwrap_or_else(|| panic!("Invalid pigment tile"));
            let mut noise = 1u32;
            for (index, pixel) in image.pixels_mut().iter_mut().enumerate() {
                let x = (index as u32 % TILE) as f32 * TAU / TILE as f32;
                let y = (index as u32 / TILE) as f32 * TAU / TILE as f32;
                noise ^= noise << 13;
                noise ^= noise >> 17;
                noise ^= noise << 5;
                let grain = (noise as f32 / u32::MAX as f32 - 0.5) * 94.;
                let pooling = 22. * (x + y.sin()).sin() + 14. * (3. * y + 2. * x).cos();
                let alpha = (193. + pooling + grain) as u8;
                *pixel = ColorU8::from_rgba(b, g, r, alpha).premultiply();
            }
            image
        });
        Paint {
            shader: Pattern::new(
                texture.as_ref(),
                SpreadMode::Repeat,
                FilterQuality::Nearest,
                opacity,
                Transform::identity(),
            ),
            ..Paint::default()
        }
    }

    pub fn render(&self, mut canvas: PixmapMut<'_>, offset: [i32; 2], progress: f32, age: f32) {
        let s = self.scale;
        let p = (PADDING * s).ceil();
        let w = canvas.width() as f32;
        let h = canvas.height() as f32;
        let color = self.ink.rgb();
        canvas.fill(Color::TRANSPARENT);
        match &self.content {
            Content::Stroke(path) => {
                let pad = self.padding;
                let length: f32 = path
                    .points()
                    .windows(2)
                    .map(|ab| ab[0].distance(ab[1]))
                    .sum();
                let dash = if progress < 1. {
                    StrokeDash::new(vec![progress * length, length], 0.)
                } else {
                    None
                };
                let mut stroke = Stroke {
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    dash,
                    ..Default::default()
                };
                for (width, paint, shift) in [
                    (8., pigment([63, 46, 92], 43), 0.95),
                    (7., pigment([255, 252, 246], 176), 0.),
                    (6., self.watercolor(0.42), 0.35),
                    (4.1, self.watercolor(1.), 0.),
                    (1.6, pigment(color, 112), -0.9),
                ] {
                    stroke.width = width * s;
                    canvas.stroke_path(
                        path,
                        &paint,
                        &stroke,
                        Transform::from_translate(pad + shift * s, pad + shift * s),
                        None,
                    );
                }
            }
            Content::Wash => {
                let width = (w - 2. * p) * progress;
                for (inset, opacity) in [(0., 0.32), (1.5 * s, 0.36)] {
                    let height = (h - 2. * (p + inset)).max(1.);
                    let band = rounded(p, p + inset, width, height, 4. * s);
                    fill(&mut canvas, &band, &self.watercolor(opacity));
                }
            }
            Content::Spotlight => {
                canvas.fill(bgra([24, 20, 49], 125));
                let b = self.bounds;
                let hole = rounded(
                    offset[0] as f32,
                    offset[1] as f32,
                    (b.right - b.left) as f32,
                    (b.bottom - b.top) as f32,
                    CORNER * s,
                );
                let erase = Paint {
                    blend_mode: BlendMode::Clear,
                    ..Paint::default()
                };
                fill(&mut canvas, &hole, &erase);
                border(&mut canvas, &hole, 3. * s, &pigment(color, 214));
            }
            Content::Ripple => {
                const PERIOD: f32 = 1.35;
                for delay in [0., 0.33, 0.66] {
                    let t = (age / PERIOD - delay).rem_euclid(1.);
                    let radius = (5. + (RIPPLE_RADIUS - 5.) * t) * s;
                    let ring = PathBuilder::from_circle(w * 0.5, h * 0.5, radius)
                        .unwrap_or_else(|| panic!("Invalid ripple radius"));
                    let alpha = (1. - t).powi(2);
                    border(
                        &mut canvas,
                        &ring,
                        6. * s,
                        &pigment([255, 255, 255], (190. * alpha) as u8),
                    );
                    border(
                        &mut canvas,
                        &ring,
                        3.5 * s,
                        &pigment(color, (255. * alpha) as u8),
                    );
                }
            }
            Content::Label(label) => {
                let card = rounded(p, p, w - 2. * p, h - 2. * p, CORNER * s);
                fill(&mut canvas, &card, &pigment([255, 252, 248], 250));
                border(&mut canvas, &card, 2. * s, &pigment(color, 240));
                let inset = (LABEL_INSET * s).round();
                let accent = rounded(
                    p + inset * 0.75,
                    p + inset,
                    4. * s,
                    h - 2. * (p + inset),
                    2. * s,
                );
                fill(&mut canvas, &accent, &pigment(color, 255));
                let stride = canvas.width() as usize;
                let data = canvas.data_mut();
                let left = (p + 2. * inset) as usize;
                let top = (p + inset) as usize;
                for (row, mask) in label
                    .coverage
                    .chunks_exact(label.width as usize)
                    .enumerate()
                {
                    let start = ((row + top) * stride + left) * 4;
                    for (pixel, &coverage) in
                        data[start..].as_chunks_mut::<4>().0.iter_mut().zip(mask)
                    {
                        let a = u32::from(coverage);
                        for (channel, ink) in pixel.iter_mut().zip([86u32, 51, 58, 255]) {
                            *channel = ((ink * a + u32::from(*channel) * (255 - a)) / 255) as u8;
                        }
                    }
                }
            }
        }
    }
}

impl Ink {
    fn rgb(self) -> [u8; 3] {
        match self {
            Self::Rose => [232, 78, 123],
            Self::Mint => [17, 168, 152],
            Self::Violet => [137, 99, 211],
            Self::Gold => [255, 188, 45],
            Self::Blue => [65, 136, 224],
        }
    }
}

// Win32 reads the same premultiplied pixels as BGRA.
fn bgra([r, g, b]: [u8; 3], alpha: u8) -> Color {
    Color::from_rgba8(b, g, r, alpha)
}

fn pigment(color: [u8; 3], alpha: u8) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(bgra(color, alpha));
    paint
}

fn fill(canvas: &mut PixmapMut<'_>, path: &Path, paint: &Paint<'_>) {
    canvas.fill_path(path, paint, FillRule::Winding, Transform::identity(), None);
}

fn border(canvas: &mut PixmapMut<'_>, path: &Path, width: f32, paint: &Paint<'_>) {
    canvas.stroke_path(
        path,
        paint,
        &Stroke {
            width,
            ..Stroke::default()
        },
        Transform::identity(),
        None,
    );
}

fn round_box(x: f32, y: f32, w: f32, h: f32, r: f32) -> Vec<Point> {
    const CORNER_STEPS: usize = 10;
    let r = r.min(w * 0.5).min(h * 0.5);
    let mut points = vec![Point::from_xy(x + r, y)];
    for (i, (cx, cy)) in [(w - r, r), (w - r, h - r), (r, h - r), (r, r)]
        .into_iter()
        .enumerate()
    {
        for step in 0..=CORNER_STEPS {
            let angle = (i as f32 - 1. + step as f32 / CORNER_STEPS as f32) * FRAC_PI_2;
            points.push(Point::from_xy(
                x + cx + r * angle.cos(),
                y + cy + r * angle.sin(),
            ));
        }
    }
    points
}

fn rounded(x: f32, y: f32, w: f32, h: f32, r: f32) -> Path {
    let mut path = PathBuilder::new();
    path.move_to(x + r.min(w * 0.5).min(h * 0.5), y);
    for point in round_box(x, y, w, h, r) {
        path.line_to(point.x, point.y);
    }
    path.close();
    path.finish()
        .unwrap_or_else(|| panic!("Invalid rounded box"))
}

fn brush(points: &[Point], scale: f32) -> Path {
    const STEP: f32 = 7.;
    let mut path = PathBuilder::new();
    path.move_to(points[0].x, points[0].y);
    let mut travel = 0.;
    for ab in points.windows(2) {
        let delta = ab[1] - ab[0];
        let length = delta.length();
        let steps = (length / (STEP * scale)).ceil() as usize;
        for step in 1..=steps {
            let t = step as f32 / steps as f32;
            let phase = (travel + length * t) / scale;
            let wobble = (0.75 * (phase / 16.).sin() + 0.31 * (phase / 4.7).sin()) * scale;
            let mut point = delta;
            point.scale(t);
            point += ab[0];
            if step < steps || (steps == 1 && length > 0.) {
                point.x -= delta.y / length * wobble;
                point.y += delta.x / length * wobble;
            }
            path.line_to(point.x, point.y);
        }
        travel += length;
    }
    path.finish()
        .unwrap_or_else(|| panic!("Invalid doodle stroke"))
}
