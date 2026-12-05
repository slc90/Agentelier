use agentelier_ui_agent_host::{AvatarFile, AvatarFormat};
use bevy::{
    asset::RenderAssetUsages,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};
use image::{ImageFormat, ImageReader, guess_format, imageops::FilterType};
use std::{
    fs,
    io::{self, Cursor, Write},
    path::Path,
    sync::Arc,
};
use tempfile::NamedTempFile;
use tracing::error;

#[derive(Clone)]
pub(super) struct Original {
    bytes: Arc<[u8]>,
    format: AvatarFormat,
}

pub(super) struct Loaded {
    pub original: Original,
    pub image: Image,
    pub pixels: UVec2,
}

impl Loaded {
    pub fn read(path: &Path, texture_limit: u32) -> io::Result<Self> {
        let bytes = fs::read(path)
            .map_err(|reason| io::Error::other(format!("无法读取头像图片：{reason}")))?;
        let (format, kind) = match guess_format(&bytes) {
            Ok(ImageFormat::Png) => (AvatarFormat::Png, ImageFormat::Png),
            Ok(ImageFormat::Jpeg) => (AvatarFormat::Jpeg, ImageFormat::Jpeg),
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "头像必须是 PNG 或 JPEG 图片",
                ));
            }
        };
        let mut reader = ImageReader::with_format(Cursor::new(&bytes), kind);
        reader.no_limits();
        let decoded = reader.decode().map_err(|reason| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("无法解码头像图片：{reason}"),
            )
        })?;
        let pixels = UVec2::new(decoded.width(), decoded.height());
        let rgba = if pixels.max_element() > texture_limit {
            decoded
                .resize(texture_limit, texture_limit, FilterType::Triangle)
                .into_rgba8()
        } else {
            decoded.into_rgba8()
        };
        let image = Image::new(
            Extent3d {
                width: rgba.width(),
                height: rgba.height(),
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            rgba.into_raw(),
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
        );
        Ok(Self {
            original: Original {
                bytes: bytes.into(),
                format,
            },
            image,
            pixels,
        })
    }

    pub fn restore(directory: &Path, file: AvatarFile, texture_limit: u32) -> io::Result<Self> {
        let loaded = Self::read(&file.path(directory), texture_limit)?;
        if loaded.original.format != file.format() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "已保存的头像原图与配置格式不一致",
            ));
        }
        Ok(loaded)
    }
}

impl Original {
    pub fn stage(&self, directory: &Path) -> io::Result<StagedOriginal> {
        fs::create_dir_all(directory)?;
        let mut temporary = NamedTempFile::with_prefix_in(".avatar-", directory)?;
        temporary.write_all(&self.bytes)?;
        temporary.as_file().sync_all()?;
        Ok(StagedOriginal {
            file: AvatarFile::new(self.format),
            temporary,
        })
    }
}

pub(super) struct StagedOriginal {
    file: AvatarFile,
    temporary: NamedTempFile,
}

impl StagedOriginal {
    pub fn publish(self, directory: &Path) -> io::Result<AvatarFile> {
        self.temporary
            .persist_noclobber(self.file.path(directory))
            .map_err(|reason| reason.error)?;
        Ok(self.file)
    }
}

pub(super) fn discard(file: AvatarFile, directory: &Path) {
    let path = file.path(directory);
    if let Err(reason) = fs::remove_file(&path)
        && reason.kind() != io::ErrorKind::NotFound
    {
        error!(%reason, path = %path.display(), "无法清理不再引用的头像原图");
    }
}
