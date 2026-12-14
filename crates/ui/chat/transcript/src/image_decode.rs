use crate::artifact_animation::{DecodedImage, render_image};
use image::{ImageDecoder, ImageReader};
use std::io::{BufRead, Seek};

pub(super) fn decode(
    mut original: impl BufRead + Seek,
) -> Result<(image::ImageFormat, DecodedImage), String> {
    let format =
        image::guess_format(original.fill_buf().map_err(decode_error)?).map_err(decode_error)?;
    let decoded = decode_image(original, format)?;
    Ok((format, decoded))
}

fn decode_image(
    mut original: impl BufRead + Seek,
    format: image::ImageFormat,
) -> Result<DecodedImage, String> {
    let format = match format {
        image::ImageFormat::Jpeg => image::ImageFormat::Jpeg,
        image::ImageFormat::Png => {
            let control = png::Decoder::new(&mut original)
                .read_info()
                .map_err(decode_error)?
                .info()
                .animation_control()
                .copied();
            original.rewind().map_err(decode_error)?;
            if let Some(control) = control
                && control.num_frames > 1
            {
                let plays = (control.num_plays != 0).then_some(control.num_plays);
                return DecodedImage::animated(original, format, plays).map_err(decode_error);
            }
            image::ImageFormat::Png
        }
        image::ImageFormat::WebP => {
            let loops = {
                let decoder = image_webp::WebPDecoder::new(&mut original).map_err(decode_error)?;
                (decoder.is_animated() && decoder.num_frames() > 1).then(|| decoder.loop_count())
            };
            original.rewind().map_err(decode_error)?;
            if let Some(loops) = loops {
                let plays = match loops {
                    image_webp::LoopCount::Forever => None,
                    image_webp::LoopCount::Times(count) => Some(u32::from(count.get())),
                };
                return DecodedImage::animated(original, format, plays).map_err(decode_error);
            }
            image::ImageFormat::WebP
        }
        image::ImageFormat::Gif => {
            let (repeat, animated) = {
                let mut options = gif::DecodeOptions::new();
                options.skip_frame_decoding(true);
                let mut reader = options.read_info(&mut original).map_err(decode_error)?;
                let animated = reader.read_next_frame().map_err(decode_error)?.is_some()
                    && reader.next_frame_info().map_err(decode_error)?.is_some();
                (reader.repeat(), animated)
            };
            original.rewind().map_err(decode_error)?;
            if animated {
                let plays = match repeat {
                    gif::Repeat::Infinite => None,
                    gif::Repeat::Finite(repetitions) => Some(u32::from(repetitions) + 1),
                };
                return DecodedImage::animated(original, format, plays).map_err(decode_error);
            }
            image::ImageFormat::Gif
        }
        image::ImageFormat::Bmp => image::ImageFormat::Bmp,
        _ => return Err("不支持的图片格式。".into()),
    };
    decode_static(original, format).map(|image| DecodedImage::still(render_image(image)))
}

pub(super) fn decode_static(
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
