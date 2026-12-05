use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AvatarSettings {
    pub original: AvatarFile,
    pub center: [f32; 2],
    pub zoom: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AvatarFormat {
    Png,
    Jpeg,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AvatarFile {
    id: Uuid,
    format: AvatarFormat,
}

impl AvatarFile {
    pub fn new(format: AvatarFormat) -> Self {
        Self {
            id: Uuid::new_v4(),
            format,
        }
    }

    pub fn format(self) -> AvatarFormat {
        self.format
    }

    pub fn path(self, directory: &Path) -> PathBuf {
        let extension = match self.format {
            AvatarFormat::Png => "png",
            AvatarFormat::Jpeg => "jpg",
        };
        directory.join(format!("avatar-{}.{extension}", self.id))
    }
}
