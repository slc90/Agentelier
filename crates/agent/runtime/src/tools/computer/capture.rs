use super::native::bounds;
use agentelier_agent_desktop::{
    Bounds, CaptureSource, DesktopError, DesktopResult, ScreenCapture, Windows, display_bounds,
    doodle::{Mark, Shape},
};
use agentelier_agent_session_store::ToolAttachment;
use image::{
    ExtendedColorType, ImageEncoder, RgbImage, codecs::png::PngEncoder, imageops::thumbnail,
};
use rhai::{Array, Dynamic, Map};
use std::time::Instant;
use uuid::Uuid;

pub(super) const MAX_EDGE: u32 = 1920;
const WEBP_QUALITY: f32 = 82.0;
const LOSSLESS_PIXELS: u32 = 512 * 512;

pub(super) struct Frame {
    pub(super) geometry: Geometry,
    step: usize,
    pub(super) attachment: ToolAttachment,
}

pub(super) struct Geometry {
    source: CaptureSource,
    area: Bounds,
    monitors: Vec<Bounds>,
    width: u32,
    height: u32,
}

impl Frame {
    pub(super) fn encode(capture: ScreenCapture, step: usize) -> DesktopResult<Self> {
        let ScreenCapture {
            source,
            area,
            monitors,
            width,
            height,
            rgb,
        } = capture;
        let start = Instant::now();
        let image = RgbImage::from_raw(width, height, rgb)
            .unwrap_or_else(|| panic!("Desktop capture is missing RGB pixels"));
        let edge = width.max(height);
        let image = if edge > MAX_EDGE {
            let scale = |length: u32| {
                ((u64::from(length) * u64::from(MAX_EDGE) + u64::from(edge / 2)) / u64::from(edge))
                    .max(1) as u32
            };
            thumbnail(&image, scale(width), scale(height))
        } else {
            image
        };
        let (width, height) = image.dimensions();
        let (mime, bytes) = if edge <= MAX_EDGE && width * height <= LOSSLESS_PIXELS {
            let mut bytes = Vec::new();
            PngEncoder::new(&mut bytes)
                .write_image(&image, width, height, ExtendedColorType::Rgb8)
                .map_err(|error| DesktopError::new("capture_failed", error.to_string()))?;
            ("image/png", bytes)
        } else {
            let mut config = webp::WebPConfig::new()
                .unwrap_or_else(|_| panic!("Unable to initialize WebP capture encoder"));
            config.quality = WEBP_QUALITY;
            config.method = 2;
            let bytes = webp::Encoder::from_rgb(&image, width, height)
                .encode_advanced(&config)
                .map_err(|error| DesktopError::new("capture_failed", format!("{error:?}")))?;
            ("image/webp", bytes.to_vec())
        };
        tracing::debug!(
            edge,
            width,
            height,
            mime,
            bytes = bytes.len(),
            encode_ms = start.elapsed().as_millis(),
            "已编码桌面截图"
        );
        Ok(Self {
            geometry: Geometry {
                source,
                area,
                monitors,
                width,
                height,
            },
            step,
            attachment: ToolAttachment {
                mime: mime.to_owned(),
                bytes,
            },
        })
    }

    pub(super) fn information(&self) -> Map {
        let Geometry {
            source,
            area,
            monitors,
            width,
            height,
        } = &self.geometry;
        let monitors: Array = monitors.iter().copied().map(bounds).collect();
        let mut result = Map::from_iter([
            ("area".into(), bounds(*area)),
            ("monitors".into(), Dynamic::from_array(monitors)),
            ("width".into(), Dynamic::from(i64::from(*width))),
            ("height".into(), Dynamic::from(i64::from(*height))),
            ("action".into(), Dynamic::from(self.step as i64)),
        ]);
        if let CaptureSource::Window { id, bounds: window } = *source {
            result.insert("window_id".into(), Dynamic::from(id.to_string()));
            result.insert("window_bounds".into(), bounds(window));
        }
        result
    }

    pub(super) fn description(&self, image_input: bool) -> String {
        let subject = match self.geometry.source {
            CaptureSource::Desktop => "desktop".to_owned(),
            CaptureSource::Window { id, .. } => format!("window {id}"),
        };
        let mut text = format!(
            "Screenshot of {subject}: {} × {} pixels at action #{}. Use screen_at or window_at to map these image pixels. Later actions may change the view.",
            self.geometry.width, self.geometry.height, self.step,
        );
        if !image_input {
            text.push_str(
                " Image omitted because this request's model does not accept image input.",
            );
        }
        text
    }
}

impl Geometry {
    pub(super) fn speech_mark(
        &self,
        windows: &Windows,
        [x, y, width, height]: [i32; 4],
    ) -> DesktopResult<Mark> {
        if width <= 0 || height <= 0 {
            return Err(DesktopError::new(
                "invalid_doodle",
                "Use a positive width and height.",
            ));
        }
        let x = i64::from(x);
        let y = i64::from(y);
        let (left, top) = self.screen_at(windows, x, y)?;
        let (right, bottom) =
            self.screen_at(windows, x + i64::from(width) - 1, y + i64::from(height) - 1)?;
        let (window, origin_x, origin_y) = match self.source {
            CaptureSource::Window { id, bounds } => {
                (Some(windows.identity(id)?), bounds.left, bounds.top)
            }
            CaptureSource::Desktop => (None, 0, 0),
        };
        let rect = [
            left - i64::from(origin_x),
            top - i64::from(origin_y),
            right - left + 1,
            bottom - top + 1,
        ]
        .map(|n| {
            i32::try_from(n).unwrap_or_else(|_| panic!("Screen rectangle outside Windows bounds"))
        });
        Ok(Mark {
            shape: Shape::Rect(rect),
            window,
            color: None,
            ms: None,
            part: Some(1),
        })
    }

    pub(super) fn screen_at(&self, windows: &Windows, x: i64, y: i64) -> DesktopResult<(i64, i64)> {
        if display_bounds()? != self.monitors {
            return Err(stale("The display layout changed."));
        }
        if let CaptureSource::Window { id, bounds } = self.source
            && !matches!(windows.bounds(id), Ok(current) if current == bounds)
        {
            return Err(stale(
                "The captured window moved, resized, or became unavailable.",
            ));
        }
        if !(0..i64::from(self.width)).contains(&x) || !(0..i64::from(self.height)).contains(&y) {
            return Err(DesktopError::new(
                "pixel_out_of_bounds",
                "Use a pixel within the last screenshot.",
            ));
        }
        let point = (
            pixel_center(x, self.area.left, self.area.right, self.width),
            pixel_center(y, self.area.top, self.area.bottom, self.height),
        );
        if !self
            .monitors
            .iter()
            .any(|&monitor| contains(monitor, point))
        {
            return Err(DesktopError::new(
                "point_offscreen",
                "That pixel falls between displays.",
            ));
        }
        Ok(point)
    }

    pub(super) fn image_at(&self, windows: &Windows, x: i64, y: i64) -> DesktopResult<(i64, i64)> {
        if !contains(self.area, (x, y)) || !self.monitors.iter().any(|&m| contains(m, (x, y))) {
            return Err(DesktopError::new(
                "point_outside_capture",
                "Point not visible in the last capture.",
            ));
        }
        let map = |v: i64, a: i32, b: i32, len: u32| {
            (2 * (v - i64::from(a)) + 1) * i64::from(len) / (2 * (i64::from(b) - i64::from(a)))
        };
        let p = (
            map(x, self.area.left, self.area.right, self.width),
            map(y, self.area.top, self.area.bottom, self.height),
        );
        self.screen_at(windows, p.0, p.1)?;
        Ok(p)
    }

    pub(super) fn window_at(
        &self,
        windows: &Windows,
        target: Uuid,
        x: i64,
        y: i64,
    ) -> DesktopResult<(i64, i64)> {
        let screen = self.screen_at(windows, x, y)?;
        let area = match self.source {
            CaptureSource::Window { id, bounds } if id == target => bounds,
            _ => windows.bounds(target)?,
        };
        if !contains(area, screen) {
            return Err(DesktopError::new(
                "point_outside_window",
                "The screenshot pixel is outside the specified window.",
            ));
        }
        Ok((
            screen.0 - i64::from(area.left),
            screen.1 - i64::from(area.top),
        ))
    }
}

fn pixel_center(index: i64, start: i32, end: i32, pixels: u32) -> i64 {
    let span = i64::from(end) - i64::from(start);
    // The capture and encoded axes fit in i32, so the doubled center and span fit in i64.
    i64::from(start) + (2 * index + 1) * span / (2 * i64::from(pixels))
}

fn contains(area: Bounds, (x, y): (i64, i64)) -> bool {
    (i64::from(area.left)..i64::from(area.right)).contains(&x)
        && (i64::from(area.top)..i64::from(area.bottom)).contains(&y)
}

fn stale(message: &str) -> DesktopError {
    DesktopError::new(
        "stale_screenshot",
        format!("{message} Take a new screenshot."),
    )
}
