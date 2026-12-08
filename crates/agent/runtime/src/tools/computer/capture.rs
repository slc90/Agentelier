use super::native::bounds;
use agentelier_agent_desktop::{
    Bounds, CaptureSource, DesktopError, DesktopResult, ScreenCapture, Windows, display_bounds,
};
use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
use rhai::{Array, Dynamic, Map};
use uuid::Uuid;

pub(super) struct Frame {
    pub(super) geometry: Geometry,
    step: usize,
    pub(super) png: Vec<u8>,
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
        let mut png = Vec::new();
        PngEncoder::new(&mut png)
            .write_image(&rgb, width, height, ExtendedColorType::Rgb8)
            .map_err(|error| DesktopError::new("capture_failed", error.to_string()))?;
        Ok(Self {
            geometry: Geometry {
                source,
                area,
                monitors,
                width,
                height,
            },
            step,
            png,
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
            "Last successful screenshot of {subject}: {} × {} pixels, captured at native action #{} before any subsequent native actions.",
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
