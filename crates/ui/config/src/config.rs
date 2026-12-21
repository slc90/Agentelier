use crate::VoiceModel;
use agentelier_bridge_connection::{
    CredentialDirectoryError, ModelSelection, check_login_directory,
};
use bevy::prelude::*;
use bevy_widgetry::path_display::simplify_path;
use serde::{Deserialize, Serialize, Serializer};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;
use tracing::warn;

mod avatar;
pub use avatar::{AvatarFile, AvatarFormat, AvatarSettings};

const DEFAULT_SCALE_FACTOR: f32 = 1.25;
pub const ALLOWED_SCALE_FACTORS: [f32; 4] = [1.0, 1.25, 1.5, 2.0];
#[cfg(feature = "brp")]
const DEFAULT_BRP_PORT: u16 = 15702;
#[cfg(feature = "brp")]
const DEFAULT_BRP_RENDER_PORT: u16 = 15703;
#[cfg(feature = "brp")]
const BRP_PORT_RANGE: std::ops::RangeInclusive<u16> = 1024..=65534;

#[derive(Resource, Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppConfig {
    scale_factor: f32,
    #[serde(default)]
    skip_startup_splash: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    voice_enabled: bool,
    #[serde(default = "default_voice_model")]
    voice_model: VoiceModel,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    microphone_enabled: bool,
    #[serde(default, skip_serializing)]
    speaker_profile: Option<Vec<f32>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    speaker_filter: bool,
    // Rejecting the retired field would discard the login directory with the entire config.
    #[serde(default, rename = "openai_api_enabled", skip_serializing)]
    _retired_image_switch: serde::de::IgnoredAny,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model_defaults: Option<ModelSelection>,
    #[cfg(feature = "brp")]
    #[serde(default = "default_brp_enabled")]
    brp_enabled: bool,
    #[cfg(feature = "brp")]
    #[serde(default = "default_brp_port")]
    brp_port: u16,
    #[cfg(feature = "brp")]
    #[serde(default = "default_brp_render_port")]
    brp_render_port: u16,
    #[cfg(not(feature = "brp"))]
    #[serde(default, rename = "brp_enabled", skip_serializing)]
    _legacy_brp_enabled: serde::de::IgnoredAny,
    #[cfg(not(feature = "brp"))]
    #[serde(default, rename = "brp_port", skip_serializing)]
    _legacy_brp_port: serde::de::IgnoredAny,
    #[cfg(not(feature = "brp"))]
    #[serde(default, rename = "brp_render_port", skip_serializing)]
    _legacy_brp_render_port: serde::de::IgnoredAny,
    #[serde(default, serialize_with = "serialize_login_directory")]
    login_directory: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    user_avatar: Option<AvatarSettings>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            scale_factor: DEFAULT_SCALE_FACTOR,
            skip_startup_splash: false,
            voice_enabled: false,
            voice_model: default_voice_model(),
            microphone_enabled: false,
            speaker_profile: None,
            speaker_filter: false,
            _retired_image_switch: serde::de::IgnoredAny,
            model_defaults: None,
            #[cfg(feature = "brp")]
            brp_enabled: default_brp_enabled(),
            #[cfg(feature = "brp")]
            brp_port: default_brp_port(),
            #[cfg(feature = "brp")]
            brp_render_port: default_brp_render_port(),
            #[cfg(not(feature = "brp"))]
            _legacy_brp_enabled: serde::de::IgnoredAny,
            #[cfg(not(feature = "brp"))]
            _legacy_brp_port: serde::de::IgnoredAny,
            #[cfg(not(feature = "brp"))]
            _legacy_brp_render_port: serde::de::IgnoredAny,
            login_directory: None,
            user_avatar: None,
        }
    }
}

impl AppConfig {
    pub fn model_defaults(&self) -> Option<&ModelSelection> {
        self.model_defaults.as_ref()
    }

    pub fn save_model_defaults(
        &mut self,
        file: &ConfigFile,
        selection: &ModelSelection,
    ) -> io::Result<()> {
        let mut proposed = self.clone();
        proposed.model_defaults = Some(selection.clone());
        file.replace(&proposed)?;
        *self = proposed;
        Ok(())
    }

    pub fn scale_factor(&self) -> f32 {
        self.scale_factor
    }

    pub fn skip_startup_splash(&self) -> bool {
        self.skip_startup_splash
    }

    pub fn speaker_filter(&self) -> bool {
        self.speaker_filter
    }
    pub fn speaker_profile(&self) -> Option<&[f32]> {
        self.speaker_profile.as_deref()
    }

    pub fn save_speaker_profile(
        &mut self,
        file: &ConfigFile,
        profile: Option<Vec<f32>>,
    ) -> io::Result<()> {
        let mut proposed = self.clone();
        if profile.is_none() && self.speaker_filter {
            proposed.microphone_enabled = false;
        }
        proposed.speaker_filter = profile.is_some();
        proposed.speaker_profile = profile;
        let changed = proposed.speaker_filter != self.speaker_filter
            || proposed.microphone_enabled != self.microphone_enabled;
        if changed {
            file.replace(&proposed)?;
        }
        if let Err(error) = file.write_profile(proposed.speaker_profile.as_deref()) {
            if changed && let Err(rollback) = file.replace(self) {
                return Err(io::Error::other(format!(
                    "声纹写入失败：{error}，恢复开关设置失败：{rollback}"
                )));
            }
            return Err(error);
        }
        *self = proposed;
        Ok(())
    }

    pub fn save_speaker_filter(&mut self, file: &ConfigFile, enabled: bool) -> io::Result<bool> {
        if self.speaker_filter == enabled {
            return Ok(false);
        }
        if enabled && self.speaker_profile.is_none() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "请先录入声纹"));
        }
        let mut proposed = self.clone();
        proposed.speaker_filter = enabled;
        file.replace(&proposed)?;
        *self = proposed;
        Ok(true)
    }

    pub fn microphone_enabled(&self) -> bool {
        self.microphone_enabled
    }

    pub fn save_microphone_enabled(
        &mut self,
        file: &ConfigFile,
        enabled: bool,
    ) -> io::Result<bool> {
        if self.microphone_enabled == enabled {
            return Ok(false);
        }
        let mut proposed = self.clone();
        proposed.microphone_enabled = enabled;
        file.replace(&proposed)?;
        *self = proposed;
        Ok(true)
    }

    pub fn voice_enabled(&self) -> bool {
        self.voice_enabled
    }

    pub fn voice_model(&self) -> VoiceModel {
        self.voice_model
    }

    pub fn save_voice_model(&mut self, file: &ConfigFile, model: VoiceModel) -> io::Result<bool> {
        if self.voice_model == model {
            return Ok(false);
        }
        let mut proposed = self.clone();
        proposed.voice_model = model;
        file.replace(&proposed)?;
        *self = proposed;
        Ok(true)
    }

    pub fn save_voice_enabled(&mut self, file: &ConfigFile, enabled: bool) -> io::Result<bool> {
        if self.voice_enabled == enabled {
            return Ok(false);
        }
        let mut proposed = self.clone();
        proposed.voice_enabled = enabled;
        file.replace(&proposed)?;
        *self = proposed;
        Ok(true)
    }

    pub fn save_skip_startup_splash(&mut self, file: &ConfigFile, skip: bool) -> io::Result<bool> {
        if self.skip_startup_splash == skip {
            return Ok(false);
        }
        let mut proposed = self.clone();
        proposed.skip_startup_splash = skip;
        file.replace(&proposed)?;
        *self = proposed;
        Ok(true)
    }

    #[cfg(feature = "brp")]
    pub fn brp_ports(&self) -> Option<(u16, u16)> {
        self.brp_enabled
            .then_some((self.brp_port, self.brp_render_port))
    }

    pub fn login_directory(&self) -> Option<&Path> {
        self.login_directory.as_deref()
    }

    pub fn user_avatar(&self) -> Option<AvatarSettings> {
        self.user_avatar
    }

    pub fn save_user_avatar(
        &mut self,
        file: &ConfigFile,
        avatar: AvatarSettings,
    ) -> io::Result<()> {
        let mut proposed = self.clone();
        proposed.user_avatar = Some(avatar);
        file.replace(&proposed)?;
        *self = proposed;
        Ok(())
    }

    fn validate(&self) -> io::Result<()> {
        if !ALLOWED_SCALE_FACTORS.contains(&self.scale_factor) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "scale_factor 必须为 1.0、1.25、1.5 或 2.0",
            ));
        }
        #[cfg(feature = "brp")]
        self.validate_brp_ports()?;
        Ok(())
    }

    #[cfg(feature = "brp")]
    fn validate_brp_ports(&self) -> io::Result<()> {
        if !BRP_PORT_RANGE.contains(&self.brp_port)
            || !BRP_PORT_RANGE.contains(&self.brp_render_port)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "brp_port 与 brp_render_port 必须为 1024..=65534",
            ));
        }
        if self.brp_port == self.brp_render_port {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "brp_port 与 brp_render_port 必须不同",
            ));
        }
        Ok(())
    }

    fn serialized(&self) -> io::Result<String> {
        self.validate()?;
        ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())
            .map_err(io::Error::other)
    }

    pub fn save_scale_factor(&mut self, file: &ConfigFile, scale_factor: f32) -> io::Result<bool> {
        if self.scale_factor == scale_factor {
            return Ok(false);
        }
        let mut proposed = self.clone();
        proposed.scale_factor = scale_factor;
        file.replace(&proposed)?;
        *self = proposed;
        Ok(true)
    }

    pub fn confirm_login_directory(
        &mut self,
        file: &ConfigFile,
        directory: PathBuf,
    ) -> Result<ConfirmedLoginDirectory, ConfirmLoginDirectoryError> {
        check_login_directory(&directory).map_err(ConfirmLoginDirectoryError::Directory)?;
        let mut proposed = self.clone();
        proposed.login_directory = Some(directory.clone());
        file.replace_with_stage(&proposed)
            .map_err(|(stage, source)| ConfirmLoginDirectoryError::Save {
                path: file.path.clone(),
                stage,
                source,
            })?;
        *self = proposed;
        Ok(ConfirmedLoginDirectory(directory))
    }
}

fn serialize_login_directory<S: Serializer>(
    directory: &Option<PathBuf>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    directory
        .as_deref()
        .map(|original| {
            let simplified = simplify_path(original);
            // A verbatim path can resolve differently after removing its prefix.
            if simplified != original
                && let (Ok(original_target), Ok(simplified_target)) =
                    (original.canonicalize(), simplified.canonicalize())
                && original_target == simplified_target
            {
                simplified
            } else {
                original.to_path_buf()
            }
        })
        .serialize(serializer)
}

fn default_voice_model() -> VoiceModel {
    VoiceModel::ZonoMini
}

#[cfg(feature = "brp")]
fn default_brp_enabled() -> bool {
    true
}

#[cfg(feature = "brp")]
fn default_brp_port() -> u16 {
    DEFAULT_BRP_PORT
}

#[cfg(feature = "brp")]
fn default_brp_render_port() -> u16 {
    DEFAULT_BRP_RENDER_PORT
}

#[derive(Clone)]
pub struct ConfirmedLoginDirectory(PathBuf);

impl ConfirmedLoginDirectory {
    pub fn into_path(self) -> PathBuf {
        self.0
    }
}

#[derive(Debug)]
pub enum ConfirmLoginDirectoryError {
    Directory(CredentialDirectoryError),
    Save {
        path: PathBuf,
        stage: &'static str,
        source: io::Error,
    },
}

impl fmt::Display for ConfirmLoginDirectoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Directory(reason) => reason.fmt(f),
            Self::Save { .. } => f.write_str("无法将登录凭据目录保存到应用配置"),
        }
    }
}

impl std::error::Error for ConfirmLoginDirectoryError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Directory(_) => None,
            Self::Save { source, .. } => Some(source),
        }
    }
}

#[derive(Resource)]
pub struct ConfigFile {
    path: PathBuf,
}

impl ConfigFile {
    fn create_directory(&self) -> io::Result<&std::path::Path> {
        let parent = self
            .path
            .parent()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "配置文件缺少父目录"))?;
        fs::create_dir_all(parent)?;
        Ok(parent)
    }

    fn replace(&self, config: &AppConfig) -> io::Result<()> {
        self.replace_with_stage(config).map_err(|(_, error)| error)
    }

    fn replace_with_stage(&self, config: &AppConfig) -> Result<(), (&'static str, io::Error)> {
        let content = config.serialized().map_err(|error| ("serialize", error))?;
        self.replace_content(&self.path, &content)
    }

    fn profile_path(&self) -> PathBuf {
        self.path.with_file_name("speaker_profile.ron")
    }

    fn write_profile(&self, profile: Option<&[f32]>) -> io::Result<()> {
        let path = self.profile_path();
        if let Some(vector) = profile {
            let content = ron::to_string(vector).map_err(io::Error::other)?;
            self.replace_content(&path, &content)
                .map_err(|(_, error)| error)
        } else {
            match fs::remove_file(path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                result => result,
            }
        }
    }

    fn load_profile(&self, config: &mut AppConfig) -> io::Result<()> {
        match fs::read_to_string(self.profile_path()) {
            Ok(content) => {
                config.speaker_profile = Some(ron::from_str(&content).map_err(io::Error::other)?);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if let Some(vector) = config.speaker_profile.as_deref() {
                    self.write_profile(Some(vector))?;
                }
            }
            Err(error) => return Err(error),
        }
        Ok(())
    }

    fn replace_content(&self, path: &Path, content: &str) -> Result<(), (&'static str, io::Error)> {
        let parent = self
            .create_directory()
            .map_err(|error| ("create_directory", error))?;
        let mut temporary = NamedTempFile::with_prefix_in(".agentelier-config-", parent)
            .map_err(|error| ("create_temp", error))?;
        temporary
            .write_all(content.as_bytes())
            .map_err(|error| ("write_temp", error))?;
        temporary
            .as_file()
            .sync_all()
            .map_err(|error| ("sync_temp", error))?;
        temporary
            .persist(path)
            .map_err(|failure| ("persist", failure.error))?;
        Ok(())
    }

    fn create_default(&self, config: &AppConfig) -> io::Result<()> {
        let content = config.serialized()?;
        self.create_directory()?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&self.path)?;
        file.write_all(content.as_bytes())
    }
}

pub struct LoadedConfig {
    pub config: AppConfig,
    pub file: ConfigFile,
}

pub fn load_config(path: PathBuf) -> LoadedConfig {
    let file = ConfigFile { path };
    let mut config = match fs::read_to_string(&file.path) {
        Ok(content) => match ron::from_str::<AppConfig>(&content) {
            Ok(config) => match config.validate() {
                Ok(()) => config,
                Err(error) => {
                    warn!(path = %file.path.display(), error = %error, "配置无效；采用默认值并保留原文件");
                    AppConfig::default()
                }
            },
            Err(error) => {
                warn!(path = %file.path.display(), error = %error, "配置解析失败；采用默认值并保留原文件");
                AppConfig::default()
            }
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let config = AppConfig::default();
            if let Err(error) = file.create_default(&config) {
                warn!(path = %file.path.display(), error = %error, "无法创建默认配置；继续使用内存默认值");
            }
            config
        }
        Err(error) => {
            warn!(path = %file.path.display(), error = %error, "配置读取失败；采用默认值并保留原文件");
            AppConfig::default()
        }
    };
    let embedded = config.speaker_profile.is_some();
    if let Err(error) = file.load_profile(&mut config) {
        config.speaker_profile = None;
        warn!(%error, "无法加载本机声纹，保留其他设置");
    } else if embedded && let Err(error) = file.replace(&config) {
        warn!(%error, "声纹已独立保存，无法移除配置内的旧副本");
    }
    LoadedConfig { config, file }
}
