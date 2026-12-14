use crate::animation::{DecodedImage, render_image};
use agentelier_bridge_connection::ImageSequence;
use image::{ImageDecoder, ImageReader};
use std::io::{BufRead, Seek};

pub fn decode(
    mut original: impl BufRead + Seek,
) -> Result<(image::ImageFormat, DecodedImage), String> {
    let format =
        image::guess_format(original.fill_buf().map_err(decode_error)?).map_err(decode_error)?;
    let sequence = ImageSequence::inspect(format, &mut original)?;
    original.rewind().map_err(decode_error)?;
    let decoded = match sequence {
        ImageSequence::Animated { plays } => {
            DecodedImage::animated(original, format, plays).map_err(decode_error)?
        }
        ImageSequence::Still | ImageSequence::SingleFrameAnimation => {
            DecodedImage::still(render_image(decode_static(original, format)?))
        }
    };
    Ok((format, decoded))
}

pub fn decode_static(
    original: impl BufRead + Seek,
    format: image::ImageFormat,
) -> Result<image::DynamicImage, String> {
    const MAX_IMAGE_EDGE: u32 = 8192;
    const MAX_DECODE_BYTES: u64 = 128 * 1024 * 1024;
    let mut reader = ImageReader::with_format(original, format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_EDGE);
    limits.max_image_height = Some(MAX_IMAGE_EDGE);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(decode_error)?;
    let orientation = decoder.orientation().map_err(decode_error)?;
    let mut image = image::DynamicImage::from_decoder(decoder).map_err(decode_error)?;
    image.apply_orientation(orientation);
    Ok(image)
}

fn decode_error(error: impl std::fmt::Display) -> String {
    error.to_string()
}
