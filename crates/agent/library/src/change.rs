use crate::{
    collection::{Details, Space},
    paths::{PREFIX, checked_path, indexed_name},
};
use agentelier_agent_records::temporary_write;
use schemars::JsonSchema;
use serde::Deserialize;
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

const STICKER_EDGE: u32 = 192;

#[derive(Deserialize, JsonSchema, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Action {
    Save,
    Update,
    Delete,
}

#[derive(Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Source {
    Local { path: PathBuf },
    Web { url: String },
    Text { text: String },
    Artifact { marker: String },
    UserImage { number: usize },
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SpaceChange {
    action: Action,
    #[schemars(
        description = "File path relative to data/lumi_space/collection, including extension. Folders are created automatically."
    )]
    path: String,
    #[schemars(description = "Move or rename on update. Replace contents in a separate call.")]
    move_to: Option<String>,
    pub source: Option<Source>,
    #[serde(default)]
    #[schemars(
        description = "Fit a still image source into a transparent 192x192 PNG canvas. Requires a 表情包/*.png destination."
    )]
    sticker_png: bool,
    description: Option<String>,
    tags: Option<Vec<String>>,
}

impl Space {
    pub fn save_sticker(&self, name: &str, bytes: Vec<u8>) -> io::Result<String> {
        if name.contains(['/', '\\']) {
            return Err(io::Error::other("表情名不能包含目录"));
        }
        self.change(
            SpaceChange {
                action: Action::Save,
                path: format!("表情包/{name}.png"),
                move_to: None,
                source: None,
                sticker_png: true,
                description: None,
                tags: None,
            },
            Some(Box::new(io::Cursor::new(bytes))),
        )
    }

    pub fn change(
        &self,
        change: SpaceChange,
        content: Option<Box<dyn Read>>,
    ) -> io::Result<String> {
        self.with_catalog(false, |catalog| {
            let SpaceChange {
                action,
                path,
                move_to,
                sticker_png,
                description,
                tags,
                ..
            } = change;
            let name = indexed_name(&self.root, &path)?;
            let path = checked_path(&self.root, &name)?;
            if sticker_png
                && (content.is_none() || !name.starts_with("表情包/") || !name.ends_with(".png"))
            {
                return Err(io::Error::other(
                    "制作表情包需要图片来源和表情包目录下的 .png 路径。",
                ));
            }
            let target = move_to
                .as_deref()
                .map(|name| indexed_name(&self.root, name))
                .transpose()?;
            if action != Action::Save && !path.metadata()?.is_file() {
                return Err(io::Error::other("只能修改或删除普通文件。"));
            }
            if action == Action::Delete {
                if target.is_some() || content.is_some() || description.is_some() || tags.is_some()
                {
                    return Err(io::Error::other("删除时只需传入资料路径。"));
                }
                catalog.apply(&name, None, || fs::remove_file(&path))?;
                return Ok(format!("{PREFIX}{name}"));
            }
            let mut details = if action == Action::Save {
                if content.is_none() || target.is_some() {
                    return Err(io::Error::other("收藏时请提供来源和保存路径。"));
                }
                Details::default()
            } else {
                catalog.details(&name)?
            };
            if let Some(description) = description {
                details.description = description;
            }
            if let Some(tags) = tags {
                details.tags = tags;
            }
            let final_name = target.as_ref().unwrap_or(&name);
            catalog.apply(&name, Some((final_name, &details)), || {
                if let Some(target) = &target {
                    let destination = checked_path(&self.root, target)?;
                    if content.is_some() || destination.try_exists()? {
                        return Err(io::Error::other("移动时不能替换文件内容或覆盖已有资料。"));
                    }
                    fs::create_dir_all(
                        destination
                            .parent()
                            .unwrap_or_else(|| panic!("Missing destination folder")),
                    )?;
                    // MoveFile refuses an existing target even if another process creates it after validation.
                    let unicode = |p: &Path| {
                        p.to_str()
                            .map(str::to_owned)
                            .ok_or_else(|| io::Error::other("收藏文件路径不是有效的 Unicode。"))
                    };
                    winsafe::MoveFile(&unicode(&path)?, &unicode(&destination)?)
                        .map_err(|error| io::Error::other(error.to_string()))?;
                } else if let Some(mut reader) = content {
                    let directory = path
                        .parent()
                        .unwrap_or_else(|| panic!("Missing file folder"));
                    fs::create_dir_all(directory)?;
                    let file = temporary_write(directory, |file| {
                        if !sticker_png {
                            return io::copy(&mut reader, file).map(|_| ());
                        }
                        let mut bytes = Vec::new();
                        reader.read_to_end(&mut bytes)?;
                        let image = image::load_from_memory(&bytes).map_err(io::Error::other)?;
                        let fit = image.resize(
                            STICKER_EDGE,
                            STICKER_EDGE,
                            image::imageops::FilterType::Lanczos3,
                        );
                        let mut canvas = image::RgbaImage::new(STICKER_EDGE, STICKER_EDGE);
                        image::imageops::replace(
                            &mut canvas,
                            &fit,
                            i64::from((STICKER_EDGE - fit.width()) / 2),
                            i64::from((STICKER_EDGE - fit.height()) / 2),
                        );
                        canvas
                            .write_to(file, image::ImageFormat::Png)
                            .map_err(io::Error::other)
                    })?;
                    if action == Action::Save {
                        file.persist_noclobber(path)
                    } else {
                        file.persist(path)
                    }
                    .map_err(|error| {
                        if error.error.kind() == io::ErrorKind::AlreadyExists {
                            io::Error::other(format!("收藏中已有同名文件 {name}，请换一个名称。"))
                        } else {
                            error.error
                        }
                    })?;
                }
                Ok(())
            })?;
            Ok(format!("{PREFIX}{final_name}"))
        })
    }
}
