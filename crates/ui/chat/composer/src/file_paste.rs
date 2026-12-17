use agentelier_bridge_connection::UserScreenshot;
use agentelier_ui_chat_session::DraftFile;
use base64::{Engine, engine::general_purpose::STANDARD};
use bevy::text::TextEdit;
use clipboard_win::{Clipboard, formats::FileList, get, raw::is_format_avail};
use image::{
    ImageEncoder,
    codecs::png::{CompressionType, FilterType, PngEncoder},
};
use std::path::PathBuf;

mod documents;
pub(super) mod images;

pub(super) enum Paste {
    Text(TextEdit),
    Screenshot(UserScreenshot),
    Files {
        paths: String,
        files: Vec<DraftFile>,
    },
}

pub(super) fn resolve<'a>(existing: impl Iterator<Item = &'a DraftFile>) -> Result<Paste, String> {
    if let Some(paths) = read_clipboard()? {
        return documents::prepare(paths, existing);
    }
    clipboard_image()
}

pub(super) fn clipboard_image() -> Result<Paste, String> {
    let mut clipboard =
        arboard::Clipboard::new().map_err(|error| format!("无法访问剪贴板（{error}）"))?;
    let image = match clipboard.get_image() {
        Ok(image) => image,
        Err(arboard::Error::ContentNotAvailable) => return Ok(Paste::Text(TextEdit::Paste)),
        Err(error) => return Err(format!("无法读取剪贴板图片（{error}）")),
    };
    let (Ok(width), Ok(height)) = (u32::try_from(image.width), u32::try_from(image.height)) else {
        return Err("剪贴板图片尺寸过大。".to_owned());
    };
    if width == 0 || height == 0 {
        return Err("剪贴板图片为空。".to_owned());
    }
    let mut bytes = Vec::new();
    PngEncoder::new_with_quality(&mut bytes, CompressionType::Fast, FilterType::Adaptive)
        .write_image(&image.bytes, width, height, image::ExtendedColorType::Rgba8)
        .map_err(|error| format!("无法保存剪贴板图片（{error}）"))?;
    Ok(Paste::Screenshot(UserScreenshot {
        sticker: None,
        id: uuid::Uuid::new_v4(),
        filename: None,
        width,
        height,
        png_base64: STANDARD.encode(bytes).into(),
    }))
}

fn read_clipboard() -> Result<Option<Vec<String>>, String> {
    let clipboard = Clipboard::new().map_err(|error| format!("无法打开剪贴板（{error}）"))?;
    if !is_format_avail((&FileList).into()) {
        return Ok(None);
    }
    let paths: Vec<PathBuf> = get(FileList).map_err(|error| {
        // A clipboard owner can leave delayed data unavailable without setting a Win32 error.
        if error.raw_code() == 0 {
            "剪贴板未提供文件列表。".to_owned()
        } else {
            format!("无法读取剪贴板文件列表（{error}）")
        }
    })?;
    drop(clipboard);
    if paths.is_empty() {
        return Err("剪贴板文件列表为空或无法读取。".to_owned());
    }
    let paths = paths
        .into_iter()
        .enumerate()
        .map(|(index, path)| {
            let number = index + 1;
            if !path.is_absolute() {
                return Err(format!("剪贴板中的第 {number} 条路径不是绝对路径。"));
            }
            path.into_os_string()
                .into_string()
                .map_err(|_| format!("剪贴板中的第 {number} 条路径无法转换为文本。"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Some(paths))
}
