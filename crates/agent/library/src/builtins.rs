use crate::{collection::Details, paths::checked_path};
use agentelier_agent_records::temporary_write;
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    path::Path,
};

macro_rules! artwork {
    ($($path:literal),* $(,)?) => {
        &[$(($path, include_bytes!(concat!("builtins/", $path)).as_slice())),*]
    };
}

const ARTWORK: &[(&str, &[u8])] = artwork![
    "自画像/正面半身像.png",
    "自画像/全身照.png",
    "自画像/在书桌前工作.png",
    "自画像/趴在桌上睡觉.png",
    "自画像/抱着枕头.png",
    "表情包/我听着呢.png",
    "表情包/你确定吗.png",
    "表情包/被发现了.png",
    "表情包/不愧是我.png",
    "表情包/收到.png",
    "表情包/好耶.png",
];

pub(super) fn install(
    root: &Path,
    mut index: impl FnMut(&str, &Details) -> io::Result<()>,
) -> io::Result<()> {
    let entries: BTreeMap<String, Details> =
        serde_json::from_str(include_str!("builtins/index.json"))
            .unwrap_or_else(|e| panic!("Invalid collection metadata: {e}"));
    for &(name, bytes) in ARTWORK {
        let path = checked_path(root, name)?;
        let directory = path
            .parent()
            .unwrap_or_else(|| panic!("Invalid built-in path {name}"));
        fs::create_dir_all(directory)?;
        if !path.try_exists()? {
            let file = temporary_write(directory, |file| file.write_all(bytes))?;
            file.persist_noclobber(&path).map_err(|e| e.error)?;
        } else if !path.is_file() || fs::read(&path)? != bytes {
            continue;
        }
        index(name, &entries[name])?;
    }
    Ok(())
}
