use super::unavailable;
use crate::{DesktopResult, bitmap::Surface};
use tiny_skia::PixmapMut;
use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, POINT, SIZE},
        Graphics::Gdi::{
            AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, BLENDFUNCTION, CLIP_DEFAULT_PRECIS,
            CLR_INVALID, CreateFontW, DEFAULT_CHARSET, DEFAULT_PITCH, DeleteObject, FW_SEMIBOLD,
            GdiFlush, GetTextExtentPoint32W, HGDIOBJ, MONITOR_DEFAULTTONEAREST, MonitorFromPoint,
            OUT_DEFAULT_PRECIS, SelectObject, SetBkMode, SetTextColor, TRANSPARENT, TextOutW,
        },
        UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            Input::KeyboardAndMouse::{
                MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey, VK_F9,
            },
            WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, DispatchMessageW, HWND_TOPMOST, MSG, PM_REMOVE,
                PeekMessageW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowPos,
                ULW_ALPHA, UpdateLayeredWindow, WM_CLOSE, WM_HOTKEY, WS_EX_LAYERED,
                WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
            },
        },
    },
    core::w,
};

const CLEAR_ID: i32 = 1;

pub(super) struct Shortcut;

impl Shortcut {
    #[allow(unsafe_code)]
    pub fn register() -> DesktopResult<Self> {
        unsafe {
            RegisterHotKey(
                None,
                CLEAR_ID,
                MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT,
                u32::from(VK_F9.0),
            )
        }
        .map_err(|error| unavailable(format!("Cannot reserve Ctrl+Shift+F9: {error}")))?;
        Ok(Self)
    }
}

impl Drop for Shortcut {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        unsafe { UnregisterHotKey(None, CLEAR_ID) }
            .unwrap_or_else(|error| panic!("Cannot release doodle shortcut: {error}"));
    }
}

#[allow(unsafe_code)]
pub(super) fn clear_requested() -> bool {
    let mut clear = false;
    let mut msg = MSG::default();
    unsafe {
        while PeekMessageW(&raw mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            match msg.message {
                WM_HOTKEY if msg.wParam.0 == CLEAR_ID as usize => clear = true,
                WM_CLOSE => clear = true,
                _ => {
                    DispatchMessageW(&raw const msg);
                }
            }
        }
    }
    clear
}

#[allow(unsafe_code)]
pub(super) fn scale([x, y]: [i32; 2]) -> DesktopResult<f32> {
    const BASE_DPI: f32 = 96.;
    let mut dpi = 0;
    let mut vertical = 0;
    unsafe {
        let monitor = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &raw mut dpi, &raw mut vertical)
    }
    .map_err(|error| unavailable(error.to_string()))?;
    Ok(dpi as f32 / BASE_DPI)
}

pub(super) struct Layer {
    hwnd: HWND,
    surface: Surface,
    size: SIZE,
    pub alpha: u8,
}

impl Layer {
    #[allow(unsafe_code)]
    pub fn new(width: i32, height: i32) -> DesktopResult<Self> {
        let surface = Surface::open(width, height).map_err(unavailable)?;
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOPMOST,
                w!("STATIC"),
                None,
                WS_POPUP,
                0,
                0,
                width,
                height,
                None,
                None,
                None,
                None,
            )
        }
        .map_err(|error| unavailable(error.to_string()))?;
        Ok(Self {
            hwnd,
            surface,
            size: SIZE {
                cx: width,
                cy: height,
            },
            alpha: 0,
        })
    }

    pub fn canvas(&mut self) -> PixmapMut<'_> {
        PixmapMut::from_bytes(
            self.surface.bytes(),
            self.size.cx as u32,
            self.size.cy as u32,
        )
        .unwrap_or_else(|| panic!("Invalid doodle bitmap"))
    }

    #[allow(unsafe_code)]
    pub fn present(&mut self, [x, y]: [i32; 2], alpha: u8) -> DesktopResult<()> {
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            UpdateLayeredWindow(
                self.hwnd,
                None,
                Some(&POINT { x, y }),
                Some(&self.size),
                Some(self.surface.memory),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
            .map_err(|error| unavailable(error.to_string()))?;
            if self.alpha == 0 {
                SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
                )
                .map_err(|error| unavailable(error.to_string()))?;
            }
        }
        self.alpha = alpha;
        Ok(())
    }

    #[cfg(feature = "brp")]
    #[allow(unsafe_code)]
    pub fn flags(&self) -> (bool, bool, bool) {
        use windows::Win32::UI::WindowsAndMessaging::{
            GWL_EXSTYLE, GetWindowLongW, IsWindowVisible,
        };
        unsafe {
            let style = GetWindowLongW(self.hwnd, GWL_EXSTYLE) as u32;
            let required = WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_LAYERED;
            (
                IsWindowVisible(self.hwnd).as_bool(),
                style & required.0 == required.0,
                style & WS_EX_TOPMOST.0 != 0,
            )
        }
    }
}

impl Drop for Layer {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.hwnd) }
            .unwrap_or_else(|error| panic!("Cannot close doodle layer: {error}"));
    }
}

pub(super) struct Label {
    pub width: i32,
    pub height: i32,
    pub coverage: Vec<u8>,
}

#[allow(unsafe_code)]
pub(super) fn label(value: &str, scale: f32) -> DesktopResult<Label> {
    const FONT_SIZE: f32 = 20.;
    let text: Vec<u16> = value.encode_utf16().collect();
    let mut surface = Surface::open(1, 1).map_err(unavailable)?;
    let mut size = SIZE::default();
    unsafe {
        let font = CreateFontW(
            -(FONT_SIZE * scale).round() as i32,
            0,
            0,
            0,
            FW_SEMIBOLD.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            u32::from(DEFAULT_PITCH.0),
            w!("Microsoft YaHei UI"),
        );
        if font.is_invalid() {
            return Err(unavailable("Cannot create label font."));
        }
        let select = |target: &mut Surface, draw: &mut dyn FnMut(&mut Surface) -> bool| {
            let previous = SelectObject(target.memory, HGDIOBJ(font.0));
            if previous.is_invalid() {
                return false;
            }
            let ok = draw(target);
            assert!(
                !SelectObject(target.memory, previous).is_invalid(),
                "Cannot restore doodle font"
            );
            ok
        };
        let result = (|| {
            if !select(&mut surface, &mut |s| {
                GetTextExtentPoint32W(s.memory, &text, &raw mut size).as_bool()
            }) || size.cx <= 0
                || size.cy <= 0
            {
                return Err(unavailable("Cannot measure doodle label."));
            }
            surface = Surface::open(size.cx, size.cy).map_err(unavailable)?;
            // A grayscale white-on-black mask avoids ClearType fringes on a translucent label.
            if !select(&mut surface, &mut |s| {
                SetBkMode(s.memory, TRANSPARENT) != 0
                    && SetTextColor(s.memory, COLORREF(0x00ff_ffff)).0 != CLR_INVALID
                    && TextOutW(s.memory, 0, 0, &text).as_bool()
                    && GdiFlush().as_bool()
            }) {
                return Err(unavailable("Cannot render doodle label."));
            }
            Ok(Label {
                width: size.cx,
                height: size.cy,
                coverage: surface
                    .bytes()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|p| p[0])
                    .collect(),
            })
        })();
        assert!(
            DeleteObject(HGDIOBJ(font.0)).as_bool(),
            "Cannot delete doodle font"
        );
        result
    }
}
