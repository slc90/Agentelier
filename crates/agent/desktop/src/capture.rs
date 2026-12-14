use crate::{Bounds, DesktopError, DesktopResult, bitmap::Surface, window::physical_pixels};
use uuid::Uuid;
use windows::{
    Win32::{
        Foundation::{LPARAM, RECT},
        Graphics::Gdi::{
            BitBlt, CAPTUREBLT, EnumDisplayMonitors, GdiFlush, HDC, HMONITOR, SRCCOPY,
        },
    },
    core::BOOL,
};

const COLOR_BYTES: usize = 3;
const BITMAP_PIXEL_BYTES: usize = 4;

pub struct ScreenCapture {
    pub source: CaptureSource,
    pub area: Bounds,
    pub monitors: Vec<Bounds>,
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

#[derive(Clone, Copy)]
pub enum CaptureSource {
    Desktop,
    Window { id: Uuid, bounds: Bounds },
}

pub fn capture_desktop() -> DesktopResult<ScreenCapture> {
    capture_screen(CaptureSource::Desktop)
}

pub fn capture_region(region: Bounds) -> DesktopResult<ScreenCapture> {
    capture_bounds(CaptureSource::Desktop, Some(region))
}

pub fn display_bounds() -> DesktopResult<Vec<Bounds>> {
    physical_pixels(monitor_bounds)
}

pub(crate) fn capture_screen(source: CaptureSource) -> DesktopResult<ScreenCapture> {
    capture_bounds(source, None)
}

fn capture_bounds(source: CaptureSource, region: Option<Bounds>) -> DesktopResult<ScreenCapture> {
    physical_pixels(|| {
        let monitors = monitor_bounds()?;
        let area = monitors
            .iter()
            .copied()
            .filter_map(|monitor| match source {
                CaptureSource::Desktop => {
                    region.map_or(Some(monitor), |rect| intersect(monitor, rect))
                }
                CaptureSource::Window { bounds, .. } => intersect(monitor, bounds),
            })
            .reduce(|left, right| Bounds {
                left: left.left.min(right.left),
                top: left.top.min(right.top),
                right: left.right.max(right.right),
                bottom: left.bottom.max(right.bottom),
            })
            .ok_or_else(|| match source {
                CaptureSource::Desktop if region.is_some() => DesktopError::new(
                    "region_offscreen",
                    "The capture region does not intersect any display.",
                ),
                CaptureSource::Desktop => capture_error("No desktop monitor is available."),
                CaptureSource::Window { .. } => DesktopError::new(
                    "window_offscreen",
                    "The window does not intersect any display.",
                ),
            })?;
        capture(source, area, monitors)
    })
}

pub(crate) fn intersect(left: Bounds, right: Bounds) -> Option<Bounds> {
    let overlap = Bounds {
        left: left.left.max(right.left),
        top: left.top.max(right.top),
        right: left.right.min(right.right),
        bottom: left.bottom.min(right.bottom),
    };
    (overlap.left < overlap.right && overlap.top < overlap.bottom).then_some(overlap)
}

#[allow(unsafe_code)]
fn monitor_bounds() -> DesktopResult<Vec<Bounds>> {
    unsafe extern "system" fn append(_: HMONITOR, _: HDC, rect: *mut RECT, data: LPARAM) -> BOOL {
        // EnumDisplayMonitors supplies the rectangle and caller's vector for this callback.
        let (rect, output) = unsafe { (&*rect, &mut *(data.0 as *mut Vec<Bounds>)) };
        if rect.left < rect.right && rect.top < rect.bottom {
            output.push(Bounds {
                left: rect.left,
                top: rect.top,
                right: rect.right,
                bottom: rect.bottom,
            });
        }
        BOOL(1)
    }
    let mut bounds = Vec::new();
    if !unsafe {
        EnumDisplayMonitors(None, None, Some(append), LPARAM((&raw mut bounds) as isize)).as_bool()
    } {
        return Err(capture_error(
            "Windows could not enumerate the desktop monitors.",
        ));
    }
    bounds.sort_unstable_by_key(|area: &Bounds| (area.left, area.top, area.right, area.bottom));
    Ok(bounds)
}

#[allow(unsafe_code)]
fn capture(
    source: CaptureSource,
    area: Bounds,
    monitors: Vec<Bounds>,
) -> DesktopResult<ScreenCapture> {
    let width = area.right.checked_sub(area.left).filter(|width| *width > 0);
    let height = area
        .bottom
        .checked_sub(area.top)
        .filter(|height| *height > 0);
    let (Some(width), Some(height)) = (width, height) else {
        return Err(capture_error("The capture has invalid dimensions."));
    };
    let pixels = (width as usize) * (height as usize);
    let mut surface = Surface::open(width, height).map_err(capture_error)?;
    unsafe {
        BitBlt(
            surface.memory,
            0,
            0,
            width,
            height,
            Some(surface.screen),
            area.left,
            area.top,
            SRCCOPY | CAPTUREBLT,
        )
        .map_err(|error| capture_error(error.to_string()))?;
        if !GdiFlush().as_bool() {
            return Err(capture_error(
                "Windows could not complete the desktop pixel copy.",
            ));
        }
    }
    let bgr = surface.bytes();
    let mut rgb = Vec::with_capacity(pixels * COLOR_BYTES);
    for pixel in bgr.as_chunks::<BITMAP_PIXEL_BYTES>().0 {
        rgb.extend_from_slice(&[pixel[2], pixel[1], pixel[0]]);
    }
    Ok(ScreenCapture {
        source,
        area,
        monitors,
        width: width as u32,
        height: height as u32,
        rgb,
    })
}

fn capture_error(message: impl Into<String>) -> DesktopError {
    DesktopError::new("capture_failed", message)
}
