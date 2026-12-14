use image::ImageFormat;
use std::io::{BufRead, Seek};

pub enum ImageSequence {
    Still,
    SingleFrameAnimation,
    Animated { plays: Option<u32> },
}

impl ImageSequence {
    pub fn inspect(format: ImageFormat, input: impl BufRead + Seek) -> Result<Self, String> {
        match format {
            ImageFormat::Png => {
                let reader = png::Decoder::new(input).read_info().map_err(decode_error)?;
                let Some(control) = reader.info().animation_control() else {
                    return Ok(Self::Still);
                };
                let plays = (control.num_plays != 0).then_some(control.num_plays);
                Self::animation(control.num_frames, plays)
            }
            ImageFormat::WebP => {
                let decoder = image_webp::WebPDecoder::new(input).map_err(decode_error)?;
                if !decoder.is_animated() {
                    return Ok(Self::Still);
                }
                let plays = match decoder.loop_count() {
                    image_webp::LoopCount::Forever => None,
                    image_webp::LoopCount::Times(count) => Some(u32::from(count.get())),
                };
                Self::animation(decoder.num_frames(), plays)
            }
            ImageFormat::Gif => {
                let mut options = gif::DecodeOptions::new();
                options.skip_frame_decoding(true);
                let mut reader = options.read_info(input).map_err(decode_error)?;
                reader
                    .read_next_frame()
                    .map_err(decode_error)?
                    .ok_or("GIF 中没有画面。")?;
                if reader.next_frame_info().map_err(decode_error)?.is_none() {
                    return Ok(Self::Still);
                }
                let plays = match reader.repeat() {
                    gif::Repeat::Infinite => None,
                    gif::Repeat::Finite(repetitions) => Some(u32::from(repetitions) + 1),
                };
                Ok(Self::Animated { plays })
            }
            ImageFormat::Jpeg | ImageFormat::Bmp => Ok(Self::Still),
            _ => Err("不支持的图片格式。".into()),
        }
    }

    fn animation(frames: u32, plays: Option<u32>) -> Result<Self, String> {
        match frames {
            0 => Err("动图中没有画面。".into()),
            1 => Ok(Self::SingleFrameAnimation),
            _ => Ok(Self::Animated { plays }),
        }
    }
}

fn decode_error(error: impl std::fmt::Display) -> String {
    error.to_string()
}
