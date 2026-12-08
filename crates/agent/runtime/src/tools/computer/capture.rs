use super::native::bounds;
use agentelier_agent_desktop::{Bounds, CaptureSource, DesktopError, DesktopResult, ScreenCapture};
use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
use rhai::{Array, Dynamic, Map};

pub(super) struct Frame {
    source: CaptureSource,
    area: Bounds,
    monitors: Vec<Bounds>,
    width: u32,
    height: u32,
    step: usize,
    pub(super) png: Vec<u8>,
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
            source,
            area,
            monitors,
            width,
            height,
            step,
            png,
        })
    }

    pub(super) fn information(&self) -> Map {
        let monitors: Array = self.monitors.iter().copied().map(bounds).collect();
        let mut result = Map::from_iter([
            ("area".into(), bounds(self.area)),
            ("monitors".into(), Dynamic::from_array(monitors)),
            ("width".into(), Dynamic::from(i64::from(self.width))),
            ("height".into(), Dynamic::from(i64::from(self.height))),
            ("action".into(), Dynamic::from(self.step as i64)),
        ]);
        if let CaptureSource::Window { id, bounds: window } = self.source {
            result.insert("window_id".into(), Dynamic::from(id.to_string()));
            result.insert("window_bounds".into(), bounds(window));
        }
        result
    }

    pub(super) fn description(&self, image_input: bool) -> String {
        let subject = match self.source {
            CaptureSource::Desktop => "desktop".to_owned(),
            CaptureSource::Window { id, .. } => format!("window {id}"),
        };
        let mut text = format!(
            "Last successful screenshot of {subject}: {} × {} pixels, captured at native action #{} before any subsequent native actions.",
            self.width, self.height, self.step,
        );
        if !image_input {
            text.push_str(
                " Image omitted because this request's model does not accept image input.",
            );
        }
        text
    }
}
