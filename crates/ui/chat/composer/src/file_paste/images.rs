use agentelier_bridge_connection::{DocumentId, UserScreenshot};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{
    DynamicImage, ImageDecoder, ImageFormat, ImageReader, codecs::png::PngEncoder,
    imageops::FilterType,
};
use std::{
    io::{self, Cursor},
    panic::catch_unwind,
};

const MAX_DECODED_PIXELS: u64 = 10_240_000;
const MAX_EDGE: u32 = 2048;

pub(crate) fn snapshot(bytes: Vec<u8>, id: DocumentId, name: &str) -> io::Result<UserScreenshot> {
    let image = catch_unwind(|| decode(bytes))
        .map_err(|_| io::Error::other("解码器拒绝了损坏的图像数据"))??;
    let image = if image.width().max(image.height()) > MAX_EDGE {
        image.resize(MAX_EDGE, MAX_EDGE, FilterType::Triangle)
    } else {
        image
    };
    let mut png = Vec::new();
    image
        .write_with_encoder(PngEncoder::new(&mut png))
        .map_err(io::Error::other)?;
    Ok(UserScreenshot {
        sticker: None,
        id,
        filename: Some(name.to_owned()),
        width: image.width(),
        height: image.height(),
        png_base64: STANDARD.encode(png).into(),
    })
}

fn decode(bytes: Vec<u8>) -> io::Result<DynamicImage> {
    let reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    if !matches!(
        reader.format(),
        Some(
            ImageFormat::Png
                | ImageFormat::Jpeg
                | ImageFormat::Gif
                | ImageFormat::WebP
                | ImageFormat::Bmp
        )
    ) {
        return Err(io::Error::other("无法识别图片格式"));
    }
    let mut decoder = reader.into_decoder().map_err(io::Error::other)?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MAX_DECODED_PIXELS {
        return Err(io::Error::other(format!(
            "图片尺寸无效或超过 {MAX_DECODED_PIXELS} 像素"
        )));
    }
    let orientation = decoder.orientation().map_err(io::Error::other)?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(io::Error::other)?;
    image.apply_orientation(orientation);
    Ok(image)
}
