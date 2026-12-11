use bevy::text::TextEdit;
use clipboard_win::{Clipboard, formats::FileList, get, raw::is_format_avail};
use std::path::PathBuf;

pub(super) fn resolve() -> Result<TextEdit, String> {
    read_clipboard().map(|paths| match paths {
        Some(paths) => TextEdit::Insert(paths.into()),
        None => TextEdit::Paste,
    })
}

fn read_clipboard() -> Result<Option<String>, String> {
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
    Ok(Some(paths.join(" ")))
}
