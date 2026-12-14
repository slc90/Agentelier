use std::{
    fs, io,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

pub const COLLECTION: &str = "collection";
pub const PREFIX: &str = "data/lumi_space/collection/";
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
    if path.starts_with("data/lumi_space/")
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

pub(crate) fn shared_file(path: &Path) -> io::Result<bool> {
    use winsafe::{HFILE, co};
    // NTFS hard links do not set FILE_ATTRIBUTE_REPARSE_POINT.
    let (handle, _) = HFILE::CreateFile(
        path.to_str()
            .ok_or_else(|| io::Error::other("收藏文件路径不是有效的 Unicode。"))?,
        co::GENERIC::default(),
        Some(co::FILE_SHARE::READ | co::FILE_SHARE::WRITE | co::FILE_SHARE::DELETE),
        None,
        co::DISPOSITION::OPEN_EXISTING,
        co::FILE_ATTRIBUTE::NORMAL,
        Some(co::FILE_FLAG::OPEN_REPARSE_POINT),
        None,
        None,
    )
    .map_err(|error| io::Error::other(error.to_string()))?;
    let info = handle
        .GetFileInformationByHandle()
        .map_err(|error| io::Error::other(error.to_string()))?;
    Ok(info.nNumberOfLinks > 1)
}

pub(crate) fn check(path: &Path) -> io::Result<()> {
    match path.symlink_metadata() {
        Ok(meta) if linked(&meta) => Err(io::Error::other("收藏路径不能经过链接或目录联接。")),
        Ok(meta) if meta.is_file() && shared_file(path)? => {
            Err(io::Error::other("收藏不能使用与其他路径共享的硬链接文件。"))
        }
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

pub(crate) fn indexed_name(root: &Path, input: &str) -> io::Result<String> {
    let path = input.replace('\\', "/");
    let name = key(path.strip_prefix(PREFIX).unwrap_or(&path))?;
    let candidate = checked_path(root, &name)?;
    // SQLite keys are case-sensitive. Preserve the on-disk spelling of every existing component.
    let mut existing = candidate.as_path();
    while existing != root && !existing.try_exists()? {
        existing = existing
            .parent()
            .unwrap_or_else(|| panic!("Missing collection root"));
    }
    if existing == root {
        return Ok(name);
    }
    let resolved = existing.canonicalize()?;
    let mut relative = resolved
        .strip_prefix(root.canonicalize()?)
        .map_err(|_| io::Error::other("路径指向了收藏目录外的文件。"))?
        .to_owned();
    if existing != candidate {
        relative.push(
            candidate
                .strip_prefix(existing)
                .unwrap_or_else(|_| panic!("Missing collection parent")),
        );
    }
    key(relative
        .to_str()
        .ok_or_else(|| io::Error::other("收藏文件路径不是有效的 Unicode。"))?)
}

pub fn resolve(lumi_space: &Path, path: &str) -> io::Result<PathBuf> {
    let root = lumi_space.join(COLLECTION);
    checked_path(&root, &indexed_name(&root, path)?)
}
