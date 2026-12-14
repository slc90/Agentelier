use clipboard_win::{Clipboard, formats::CF_DIB, raw};
use image::{
    ImageEncoder,
    codecs::{bmp::BmpEncoder, png::PngEncoder},
};
use std::io;

pub(super) fn copy_image(pixels: image::RgbaImage) -> io::Result<()> {
    let (width, height) = pixels.dimensions();
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(&pixels, width, height, image::ExtendedColorType::Rgba8)
        .map_err(io::Error::other)?;

    // Bitmap consumers that ignore alpha would expose hidden RGB values around the edges.
    let white = u16::from(u8::MAX);
    let rgb = image::RgbImage::from_fn(width, height, |x, y| {
        let [r, g, b, a] = pixels.get_pixel(x, y).0;
        image::Rgb([r, g, b].map(|channel| {
            let coverage = (white - u16::from(channel)) * u16::from(a);
            (white - (coverage + white / 2) / white) as u8
        }))
    });
    drop(pixels);
    let mut bmp = Vec::new();
    BmpEncoder::new(&mut bmp)
        .encode(&rgb, width, height, image::ExtendedColorType::Rgb8)
        .map_err(io::Error::other)?;
    drop(rgb);

    // CF_DIB starts at the DIB header, skipping the BMP file header.
    const BMP_FILE_HEADER_SIZE: usize = 14;
    const OPEN_ATTEMPTS: usize = 10;
    let png_format = clipboard_win::register_format("PNG").ok_or_else(io::Error::last_os_error)?;
    let _clipboard = Clipboard::new_attempts(OPEN_ATTEMPTS).map_err(io::Error::other)?;
    raw::set(png_format.get(), &png).map_err(io::Error::other)?;
    raw::set_without_clear(CF_DIB, &bmp[BMP_FILE_HEADER_SIZE..]).map_err(io::Error::other)
}

// Windows file clipboard entries reference paths even after the application exits.
pub(super) fn clipboard_path(id: impl std::fmt::Display, extension: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("Agentelier-{id}.{extension}"))
}

pub(super) fn copy_file(path: std::path::PathBuf) -> io::Result<()> {
    arboard::Clipboard::new()
        .and_then(|mut clipboard| clipboard.set().file_list(&[path]))
        .map_err(io::Error::other)
}
