use agentelier_agent_session_store::{SessionImage, SessionStore};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{
    AnimationDecoder, ImageDecoder, ImageFormat, ImageReader,
    codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder},
};
use std::io::{BufReader, Cursor, Read};

const MAX_IMAGE_BYTES: u64 = 15 * 1024 * 1024;
const ANIMATION_EDIT_ERROR: &str = "动图不支持编辑，可预览、复制或另存原件。";

pub(crate) struct ReferenceImage {
    bytes: Vec<u8>,
    mime: &'static str,
    pub(crate) size: (u32, u32),
    pub(crate) direct: bool,
}

impl ReferenceImage {
    pub(crate) fn read(
        store: &SessionStore,
        source: &SessionImage,
        normalize: bool,
    ) -> Result<Self, String> {
        let mut bytes = Vec::new();
        source
            .open(store)
            .and_then(|file| file.take(MAX_IMAGE_BYTES + 1).read_to_end(&mut bytes))
            .map_err(|error| format!("无法读取来源图片：{error}"))?;
        Self::from_bytes(bytes, normalize)
    }

    fn from_bytes(bytes: Vec<u8>, normalize: bool) -> Result<Self, String> {
        if bytes.len() as u64 > MAX_IMAGE_BYTES {
            return Err("图片数据超过支持的大小。".into());
        }
        let format = image::guess_format(&bytes).map_err(decode_error)?;
        let reader = || BufReader::new(Cursor::new(&bytes));
        let animated = match format {
            ImageFormat::Png => PngDecoder::new(reader())
                .and_then(|decoder| decoder.is_apng())
                .map_err(decode_error)?,
            ImageFormat::WebP => WebPDecoder::new(reader())
                .map_err(decode_error)?
                .has_animation(),
            ImageFormat::Gif => {
                let mut frames = GifDecoder::new(reader())
                    .map_err(decode_error)?
                    .into_frames();
                let first = frames
                    .next()
                    .ok_or("GIF 中没有画面。")?
                    .map_err(decode_error)?;
                if frames.next().transpose().map_err(decode_error)?.is_some() {
                    return Err(ANIMATION_EDIT_ERROR.into());
                }
                return Self::png(first.into_buffer().into(), false);
            }
            ImageFormat::Jpeg | ImageFormat::Bmp => false,
            _ => return Err("来源图片格式不受支持。".into()),
        };
        if animated {
            return Err(ANIMATION_EDIT_ERROR.into());
        }
        let mut decoder = ImageReader::with_format(reader(), format)
            .into_decoder()
            .map_err(decode_error)?;
        let orientation = decoder.orientation().map_err(decode_error)?;
        let mut image = image::DynamicImage::from_decoder(decoder).map_err(decode_error)?;
        image.apply_orientation(orientation);
        let mime = match format {
            ImageFormat::Png => "image/png",
            ImageFormat::Jpeg => "image/jpeg",
            ImageFormat::WebP => "image/webp",
            ImageFormat::Bmp => return Self::png(image, false),
            _ => unreachable!("Unsupported reference image format reached MIME selection"),
        };
        if normalize {
            return Self::png(image, true);
        }
        Ok(Self {
            bytes,
            mime,
            size: (image.width(), image.height()),
            direct: true,
        })
    }

    fn png(image: image::DynamicImage, direct: bool) -> Result<Self, String> {
        let size = (image.width(), image.height());
        let mut output = Cursor::new(Vec::new());
        image
            .write_to(&mut output, ImageFormat::Png)
            .map_err(decode_error)?;
        Ok(Self {
            bytes: output.into_inner(),
            mime: "image/png",
            size,
            direct,
        })
    }

    pub(crate) fn data_url(&self) -> String {
        data_url(self.mime, &self.bytes)
    }
}

pub(crate) fn data_url(mime: &str, bytes: &[u8]) -> String {
    format!("data:{mime};base64,{}", STANDARD.encode(bytes))
}

fn decode_error(error: image::ImageError) -> String {
    format!("无法解码来源图片：{error}")
}
