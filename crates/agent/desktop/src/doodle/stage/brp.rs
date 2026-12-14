use super::{MAX_PIXELS, Phase, Stage, pixels};
use crate::{
    DesktopResult,
    doodle::{invalid, unavailable},
};
use schemars::JsonSchema;
use serde::Serialize;
use tiny_skia::{Pixmap, PixmapPaint, Transform};

#[derive(Serialize, JsonSchema)]
pub struct LayerState {
    session: String,
    waiting_for_part: Option<usize>,
    speaking: bool,
    following: bool,
    drawing: bool,
    visible: bool,
    click_through_no_activate: bool,
    topmost: bool,
    shortcut_registered: bool,
    bounds: [i32; 4],
    alpha: u8,
}

pub struct Snapshot {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Stage {
    pub(in crate::doodle) fn state(&self) -> Vec<LayerState> {
        self.items
            .iter()
            .map(|item| {
                let (visible, click_through_no_activate, topmost) = item.layer.flags();
                let b = item.area;
                LayerState {
                    session: item.source.session.to_string(),
                    waiting_for_part: match item.phase {
                        Phase::Waiting { part, .. } => Some(part),
                        _ => None,
                    },
                    speaking: matches!(item.phase, Phase::Narrating { .. }),
                    following: item.anchor.is_some(),
                    drawing: visible && !item.drawn,
                    visible,
                    click_through_no_activate,
                    topmost,
                    shortcut_registered: self.shortcut.is_some(),
                    bounds: [b.left, b.top, b.right - b.left, b.bottom - b.top],
                    alpha: item.layer.alpha,
                }
            })
            .collect()
    }

    pub(in crate::doodle) fn snapshot(&mut self) -> DesktopResult<Snapshot> {
        let mut visible = self
            .items
            .iter_mut()
            .filter(|item| item.layer.alpha > 0)
            .peekable();
        let mut area = visible
            .peek()
            .ok_or_else(|| invalid("No visible doodles."))?
            .area;
        for item in visible {
            area.left = area.left.min(item.area.left);
            area.top = area.top.min(item.area.top);
            area.right = area.right.max(item.area.right);
            area.bottom = area.bottom.max(item.area.bottom);
        }
        let width = (area.right - area.left) as u32;
        let height = (area.bottom - area.top) as u32;
        if pixels(area) > MAX_PIXELS {
            return Err(unavailable("The combined doodle snapshot is too large."));
        }
        let mut image = Pixmap::new(width, height)
            .ok_or_else(|| unavailable("Cannot allocate doodle snapshot."))?;
        for item in &mut self.items {
            if item.layer.alpha == 0 {
                continue;
            }
            let paint = PixmapPaint {
                opacity: f32::from(item.layer.alpha) / 255.,
                ..Default::default()
            };
            image.draw_pixmap(
                item.area.left - area.left,
                item.area.top - area.top,
                item.layer.canvas().as_ref(),
                &paint,
                Transform::identity(),
                None,
            );
        }
        let mut rgba = Vec::with_capacity(image.data().len());
        for pixel in image.pixels() {
            let color = pixel.demultiply();
            rgba.extend_from_slice(&[color.blue(), color.green(), color.red(), color.alpha()]);
        }
        Ok(Snapshot {
            width,
            height,
            rgba,
        })
    }
}
