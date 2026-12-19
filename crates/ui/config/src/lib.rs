#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

// Reuse Bevy and Widgetry dependencies linked by the UI runtime DLL.
use agentelier_ui_runtime as _;

mod config;

pub use agentelier_bridge_connection::VoiceModel;
pub use config::{
    ALLOWED_SCALE_FACTORS, AppConfig, AvatarFile, AvatarFormat, AvatarSettings, ConfigFile,
    ConfirmLoginDirectoryError, ConfirmedLoginDirectory, LoadedConfig, load_config,
};
