use std::{
    fs, io,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

pub const COLLECTION: &str = "collection";
pub const PREFIX: &str = "data/gpt_space/collection/";
pub(crate) const DATABASE: &str = "index.sqlite3";

pub(crate) fn reserved(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name == DATABASE || name.starts_with("index.sqlite3-")
}

fn invalid_component(part: &str) -> bool {
    if part.is_empty()
        || part.ends_with([' ', '.'])
        || part.contains(['<', '>', ':', '"', '|', '?', '*', '~'])
        || part.chars().any(char::is_control)
    {
        return true;
    }
    let device = part
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    matches!(
        device.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        device.strip_prefix(prefix).is_some_and(|n| {
            matches!(
                n,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    })
}

pub(crate) fn key(path: &str) -> io::Result<String> {
    let path = path.replace('\\', "/");
    let path = path.strip_prefix(PREFIX).unwrap_or(&path);
    if path.starts_with("data/gpt_space/")
        || reserved(path.split('/').next().unwrap_or_default())
        || path.split('/').any(invalid_component)
    {
        return Err(io::Error::other(
            "请使用收藏目录内的普通相对路径，不能访问上级目录、设备或索引。",
        ));
    }
    Ok(path.to_owned())
}

pub(crate) fn linked(metadata: &fs::Metadata) -> bool {
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
}

pub(crate) fn check(path: &Path) -> io::Result<()> {
    match path.symlink_metadata() {
        Ok(meta) if linked(&meta) => Err(io::Error::other("收藏路径不能经过链接或目录联接。")),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

pub(crate) fn checked_path(root: &Path, name: &str) -> io::Result<PathBuf> {
    check(root)?;
    let mut path = root.to_owned();
    for part in name.split('/') {
        path.push(part);
        check(&path)?;
    }
    Ok(path)
}

pub fn resolve(gpt_space: &Path, path: &str) -> io::Result<PathBuf> {
    checked_path(&gpt_space.join(COLLECTION), &key(path)?)
}
