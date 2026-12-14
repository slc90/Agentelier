use std::{ptr, slice};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, GetDC, HBITMAP, HDC, HGDIOBJ, ReleaseDC, SelectObject,
};

const BITMAP_PIXEL_BYTES: usize = 4;
const BITMAP_BITS_PER_PIXEL: u16 = 32;

pub(crate) struct Surface {
    pub(crate) screen: HDC,
    pub(crate) memory: HDC,
    bits: *mut u8,
    length: usize,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
}

impl Surface {
    #[allow(unsafe_code)]
    pub(crate) fn open(width: i32, height: i32) -> Result<Self, String> {
        assert!(
            width > 0 && height > 0,
            "Invalid bitmap size {width}x{height}"
        );
        let mut surface = Self {
            screen: unsafe { GetDC(None) },
            memory: HDC::default(),
            bitmap: HBITMAP::default(),
            previous: HGDIOBJ::default(),
            bits: ptr::null_mut(),
            length: 0,
        };
        if surface.screen.is_invalid() {
            return Err(String::from("The desktop screen DC is unavailable."));
        }
        surface.memory = unsafe { CreateCompatibleDC(Some(surface.screen)) };
        if surface.memory.is_invalid() {
            return Err(String::from(
                "Windows could not allocate a compatible bitmap DC.",
            ));
        }
        let pixels = (width as usize) * (height as usize);
        let byte_count = pixels
            .checked_mul(BITMAP_PIXEL_BYTES)
            .filter(|&size| isize::try_from(size).is_ok())
            .ok_or_else(|| String::from("The bitmap is beyond the supported address space."))?;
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
        .map_err(|error| error.to_string())?;
        surface.bitmap = bitmap;
        if bits.is_null() {
            return Err(String::from("Windows did not return a bitmap buffer."));
        }
        let previous = unsafe { SelectObject(surface.memory, HGDIOBJ(bitmap.0)) };
        if previous.is_invalid() {
            return Err(String::from("Windows could not select the desktop bitmap."));
        }
        surface.previous = previous;

        surface.bits = bits.cast();
        surface.length = byte_count;
        // Initialize the DIB before exposing it as a slice, including any gaps between monitors.
        unsafe { ptr::write_bytes(surface.bits, 0, byte_count) };
        Ok(surface)
    }

    #[allow(unsafe_code)]
    pub(crate) fn bytes(&mut self) -> &mut [u8] {
        // The selected top-down 32-bit DIB owns exactly this many unpadded bytes.
        // Finish GDI drawing with GdiFlush before accessing the buffer on the CPU.
        unsafe { slice::from_raw_parts_mut(self.bits, self.length) }
    }
}

impl Drop for Surface {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        unsafe {
            if !self.previous.is_invalid() {
                assert!(
                    !SelectObject(self.memory, self.previous).is_invalid(),
                    "Could not deselect desktop bitmap"
                );
            }
            if !self.bitmap.is_invalid() {
                assert!(
                    DeleteObject(HGDIOBJ(self.bitmap.0)).as_bool(),
                    "Could not delete desktop bitmap"
                );
            }
            if !self.memory.is_invalid() {
                assert!(
                    DeleteDC(self.memory).as_bool(),
                    "Could not delete bitmap DC"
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
