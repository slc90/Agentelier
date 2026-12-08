use crate::{Bounds, DesktopError, DesktopResult, window::physical_pixels};
use std::{ptr, slice};
use uuid::Uuid;
use windows::{
    Win32::{
        Foundation::{LPARAM, RECT},
        Graphics::Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC,
            CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, EnumDisplayMonitors,
            GdiFlush, GetDC, HBITMAP, HDC, HGDIOBJ, HMONITOR, ReleaseDC, SRCCOPY, SelectObject,
        },
    },
    core::BOOL,
};

const COLOR_BYTES: usize = 3;
const BITMAP_PIXEL_BYTES: usize = 4;
const BITMAP_BITS_PER_PIXEL: u16 = 32;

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

pub fn display_bounds() -> DesktopResult<Vec<Bounds>> {
    physical_pixels(monitor_bounds)
}

pub(crate) fn capture_screen(source: CaptureSource) -> DesktopResult<ScreenCapture> {
    physical_pixels(|| {
        let monitors = monitor_bounds()?;
        let area = monitors
            .iter()
            .copied()
            .filter_map(|monitor| match source {
                CaptureSource::Desktop => Some(monitor),
                CaptureSource::Window { bounds, .. } => intersect(monitor, bounds),
            })
            .reduce(|left, right| Bounds {
                left: left.left.min(right.left),
                top: left.top.min(right.top),
                right: left.right.max(right.right),
                bottom: left.bottom.max(right.bottom),
            })
            .ok_or_else(|| match source {
                CaptureSource::Desktop => capture_error("No desktop monitor is available."),
                CaptureSource::Window { .. } => DesktopError::new(
                    "window_offscreen",
                    "The window does not intersect any display.",
                ),
            })?;
        capture(source, area, monitors)
    })
}

fn intersect(left: Bounds, right: Bounds) -> Option<Bounds> {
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
    let byte_count = pixels
        .checked_mul(BITMAP_PIXEL_BYTES)
        .filter(|&size| isize::try_from(size).is_ok())
        .ok_or_else(|| capture_error("The capture is beyond the supported address space."))?;
    let bitmap_info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: BITMAP_BITS_PER_PIXEL,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut surface = Surface::open()?;
    let mut bits = ptr::null_mut();
    let bitmap = unsafe {
        CreateDIBSection(
            Some(surface.memory),
            &raw const bitmap_info,
            DIB_RGB_COLORS,
            &raw mut bits,
            None,
            0,
        )
    }
    .map_err(|error| capture_error(error.to_string()))?;
    surface.bitmap = bitmap;
    if bits.is_null() {
        return Err(capture_error("Windows did not return a bitmap buffer."));
    }
    let previous = unsafe { SelectObject(surface.memory, HGDIOBJ(bitmap.0)) };
    if previous.is_invalid() {
        return Err(capture_error(
            "Windows could not select the screenshot bitmap.",
        ));
    }
    surface.previous = previous;
    unsafe {
        // Initialize pixels in any gaps between monitors before copying the visible desktop.
        ptr::write_bytes(bits.cast::<u8>(), 0, byte_count);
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
    // A 32-bit top-down DIB has a four-byte pixel for each column and needs no row padding.
    let bgr = unsafe { slice::from_raw_parts(bits.cast::<u8>(), byte_count) };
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

#[derive(Default)]
struct Surface {
    screen: HDC,
    memory: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
}

impl Surface {
    #[allow(unsafe_code)]
    fn open() -> DesktopResult<Self> {
        let mut surface = Self {
            screen: unsafe { GetDC(None) },
            ..Default::default()
        };
        if surface.screen.is_invalid() {
            return Err(capture_error("The desktop screen DC is unavailable."));
        }
        surface.memory = unsafe { CreateCompatibleDC(Some(surface.screen)) };
        if surface.memory.is_invalid() {
            return Err(capture_error(
                "Windows could not allocate a compatible capture DC.",
            ));
        }
        Ok(surface)
    }
}

impl Drop for Surface {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        unsafe {
            if !self.previous.is_invalid() {
                assert!(
                    !SelectObject(self.memory, self.previous).is_invalid(),
                    "Could not deselect screenshot bitmap"
                );
            }
            if !self.bitmap.is_invalid() {
                assert!(
                    DeleteObject(HGDIOBJ(self.bitmap.0)).as_bool(),
                    "Could not delete screenshot bitmap"
                );
            }
            if !self.memory.is_invalid() {
                assert!(
                    DeleteDC(self.memory).as_bool(),
                    "Could not delete screenshot DC"
                );
            }
            if !self.screen.is_invalid() {
                assert_ne!(
                    ReleaseDC(None, self.screen),
                    0,
                    "Could not release desktop DC"
                );
            }
        }
    }
}

fn capture_error(message: impl Into<String>) -> DesktopError {
    DesktopError::new("capture_failed", message)
}
