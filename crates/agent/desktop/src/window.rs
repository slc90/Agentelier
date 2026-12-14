use crate::{CaptureSource, DesktopError, DesktopResult, ScreenCapture, capture::capture_screen};
use serde::Serialize;
use std::{
    collections::HashMap,
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, RECT},
        Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
        UI::{
            HiDpi::{
                DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
                SetThreadDpiAwarenessContext,
            },
            WindowsAndMessaging::{
                EnumWindows, GA_ROOT, GetAncestor, GetForegroundWindow, GetWindowRect,
                GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
                IsWindowVisible, SetForegroundWindow,
            },
        },
    },
    core::BOOL,
};

const ACTIVATION_WAIT: Duration = Duration::from_millis(250);
const ACTIVATION_POLL: Duration = Duration::from_millis(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Bounds {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

pub struct WindowDetails {
    pub id: Uuid,
    pub title: String,
    pub bounds: Bounds,
    pub foreground: bool,
    pub minimized: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WindowIdentity {
    handle: usize,
    process: u32,
    thread: u32,
}

impl WindowIdentity {
    #[allow(unsafe_code)]
    pub(crate) fn top_level(hwnd: HWND) -> Option<Self> {
        Self::read(unsafe { GetAncestor(hwnd, GA_ROOT) })
    }

    #[allow(unsafe_code)]
    fn read(hwnd: HWND) -> Option<Self> {
        let mut process = 0;
        let thread = unsafe { GetWindowThreadProcessId(hwnd, Some(&raw mut process)) };
        (thread != 0 && process != 0).then_some(Self {
            handle: hwnd.0 as usize,
            process,
            thread,
        })
    }

    fn hwnd(self) -> HWND {
        HWND(self.handle as _)
    }

    pub(crate) fn current(self) -> DesktopResult<HWND> {
        let hwnd = self.hwnd();
        if Self::read(hwnd) == Some(self) {
            Ok(hwnd)
        } else {
            Err(unavailable())
        }
    }

    fn visible(self) -> DesktopResult<HWND> {
        let hwnd = self.current()?;
        if is_minimized(hwnd) {
            return Err(DesktopError::new(
                "window_minimized",
                "The window is minimized.",
            ));
        }
        if !is_visible(hwnd) {
            return Err(DesktopError::new("window_hidden", "The window is hidden."));
        }
        Ok(hwnd)
    }

    pub(crate) fn bounds(self) -> DesktopResult<Bounds> {
        let bounds = window_bounds(self.visible()?).ok_or_else(unavailable)?;
        self.current()?;
        Ok(bounds)
    }
}

#[derive(Default)]
pub struct Windows(HashMap<WindowIdentity, Uuid>);

impl Windows {
    pub fn identity(&self, id: Uuid) -> DesktopResult<WindowIdentity> {
        let identity = self.resolve(id)?;
        identity.current()?;
        Ok(identity)
    }

    pub fn list(&mut self) -> DesktopResult<Vec<WindowDetails>> {
        let handles = top_level_windows()?;
        self.0.retain(|identity, _| identity.current().is_ok());
        let foreground = foreground_window();
        let mut windows = Vec::new();
        for hwnd in handles {
            let Some(identity) = WindowIdentity::read(hwnd) else {
                continue;
            };
            let Some(title) = application_title(hwnd) else {
                continue;
            };
            let Some(bounds) = window_bounds(hwnd) else {
                continue;
            };
            let minimized = is_minimized(hwnd);
            if identity.current().is_err() {
                continue;
            }
            windows.push(WindowDetails {
                id: *self.0.entry(identity).or_insert_with(Uuid::new_v4),
                title,
                bounds,
                foreground: foreground == hwnd,
                minimized,
            });
        }
        Ok(windows)
    }

    pub fn activate(&self, id: Uuid, interrupted: impl Fn() -> bool) -> DesktopResult<bool> {
        let identity = self.resolve(id)?;
        identity.visible()?;
        if interrupted() {
            return Ok(false);
        }
        request_foreground(identity.current()?);
        // A foreign window's thread can process activation after SetForegroundWindow returns.
        let deadline = Instant::now() + ACTIVATION_WAIT;
        loop {
            if foreground_window() == identity.current()? {
                return Ok(true);
            }
            if interrupted() || Instant::now() >= deadline {
                return Ok(false);
            }
            thread::sleep(ACTIVATION_POLL);
        }
    }

    pub fn capture_window(&self, id: Uuid) -> DesktopResult<ScreenCapture> {
        let identity = self.resolve(id)?;
        let bounds = identity.bounds()?;
        let capture = capture_screen(CaptureSource::Window { id, bounds })?;
        identity.visible()?;
        Ok(capture)
    }

    pub fn bounds(&self, id: Uuid) -> DesktopResult<Bounds> {
        self.resolve(id)?.bounds()
    }

    fn resolve(&self, id: Uuid) -> DesktopResult<WindowIdentity> {
        self.0
            .iter()
            .find_map(|(identity, candidate)| (*candidate == id).then_some(*identity))
            .ok_or_else(unavailable)
    }
}

fn unavailable() -> DesktopError {
    DesktopError::new(
        "window_unavailable",
        "The window is no longer available. Enumerate windows again.",
    )
}

#[allow(unsafe_code)]
fn top_level_windows() -> DesktopResult<Vec<HWND>> {
    unsafe extern "system" fn append(hwnd: HWND, data: LPARAM) -> BOOL {
        // EnumWindows invokes this callback synchronously with the caller's vector.
        let handles = unsafe { &mut *(data.0 as *mut Vec<HWND>) };
        handles.push(hwnd);
        BOOL(1)
    }
    let mut handles = Vec::new();
    unsafe { EnumWindows(Some(append), LPARAM((&raw mut handles) as isize)) }
        .map_err(|error| DesktopError::new("window_enumeration_failed", error.to_string()))?;
    Ok(handles)
}

#[allow(unsafe_code)]
fn is_visible(hwnd: HWND) -> bool {
    let mut cloaked = 0_u32;
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            return false;
        }
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        )
        .is_err()
            || cloaked == 0
    }
}

#[allow(unsafe_code)]
fn application_title(hwnd: HWND) -> Option<String> {
    if !is_visible(hwnd) {
        return None;
    }
    unsafe {
        let length = GetWindowTextLengthW(hwnd);
        if length <= 0 {
            return None;
        }
        let mut title = vec![0; length as usize + 1];
        let copied = GetWindowTextW(hwnd, &mut title);
        (copied > 0).then(|| String::from_utf16_lossy(&title[..copied as usize]))
    }
}

#[allow(unsafe_code)]
fn window_bounds(hwnd: HWND) -> Option<Bounds> {
    let mut rect = RECT::default();
    unsafe {
        let dwm = DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut rect).cast(),
            size_of::<RECT>() as u32,
        );
        if dwm.is_err() || rect.right <= rect.left || rect.bottom <= rect.top {
            physical_pixels(|| GetWindowRect(hwnd, &raw mut rect)).ok()?;
        }
    }
    Some(Bounds {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    })
}

#[allow(unsafe_code)]
fn is_minimized(hwnd: HWND) -> bool {
    unsafe { IsIconic(hwnd).as_bool() }
}

#[allow(unsafe_code)]
pub(crate) fn physical_pixels<T>(action: impl FnOnce() -> T) -> T {
    struct PreviousDpi(DPI_AWARENESS_CONTEXT);

    impl Drop for PreviousDpi {
        fn drop(&mut self) {
            let Self(previous) = *self;
            if !previous.0.is_null() {
                let _restored = unsafe { SetThreadDpiAwarenessContext(previous) };
            }
        }
    }

    let _dpi = PreviousDpi(unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
    });
    action()
}

#[allow(unsafe_code)]
fn foreground_window() -> HWND {
    unsafe { GetForegroundWindow() }
}

#[allow(unsafe_code)]
fn request_foreground(hwnd: HWND) {
    let _requested = unsafe { SetForegroundWindow(hwnd) };
}
