#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

// Link the asset subsystem from the same engine DLL as the other UI crates.
#[cfg(feature = "dev")]
use bevy_dylib as _;

mod assistant;

pub use assistant::{
    assistant_avatar, assistant_compaction_atlas, assistant_compaction_motion,
    assistant_failure_atlas, assistant_failure_motion, assistant_reconnect_atlas,
    assistant_reconnect_motion, assistant_reply_atlas, assistant_reply_motion,
    assistant_tool_atlas, assistant_tool_motion,
};

use bevy_app::{App, Plugin};
use bevy_asset::{AssetPath, AssetPlugin, embedded_asset, embedded_path};
use bevy_widgetry_window::WindowFailure;

pub const SYSTEM_TRAY_ICON: &[u8] = include_bytes!("assets/system-tray/tray-icon.ico");
pub const POWER_OFF_ICON: &[u8] = include_bytes!("assets/system-tray/power-off.png");
pub const REPLY_MATH_FONT: &[u8] = include_bytes!("assets/fonts/LeteSansMath.otf");

pub fn main_window_icon() -> Result<impl Plugin, WindowFailure> {
    bevy_widgetry_window::taskbar_icon!("src/assets/system-tray/window-taskbar-icon.png")
}

pub fn install(app: &mut App) {
    assistant::install(app);
    embedded_asset!(app, "assets/backgrounds/main-window-background.png");
    embedded_asset!(app, "assets/backgrounds/window-background.wesl");
    embedded_asset!(app, "assets/backgrounds/splash-glyphs.wesl");
    embedded_asset!(app, "assets/avatars/user.svg");
    embedded_asset!(app, "assets/chat/copy.svg");
    embedded_asset!(app, "assets/chat/audio-play.svg");
    embedded_asset!(app, "assets/chat/audio-pause.svg");
    embedded_asset!(app, "assets/navigation/add.svg");
    embedded_asset!(app, "assets/navigation/folder-open.svg");
    embedded_asset!(app, "assets/navigation/settings.svg");
    embedded_asset!(app, "assets/navigation/skill.svg");
    embedded_asset!(app, "assets/navigation/mcp.svg");
    embedded_asset!(app, "assets/navigation/memory.svg");
    embedded_asset!(app, "assets/model/fast-on.svg");
    embedded_asset!(app, "assets/model/fast-off.svg");
}

pub fn main_window_background() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!(
        "assets/backgrounds/main-window-background.png"
    ))
    .with_source("embedded")
}

pub fn window_background_shader() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/backgrounds/window-background.wesl"))
        .with_source("embedded")
}

pub fn splash_glyph_shader() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/backgrounds/splash-glyphs.wesl"))
        .with_source("embedded")
}

pub fn user_avatar() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/avatars/user.svg")).with_source("embedded")
}

pub fn copy_reply_icon() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/chat/copy.svg")).with_source("embedded")
}

pub fn audio_play_icon() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/chat/audio-play.svg")).with_source("embedded")
}

pub fn audio_pause_icon() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/chat/audio-pause.svg")).with_source("embedded")
}

pub fn add_icon() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/navigation/add.svg")).with_source("embedded")
}

pub fn open_folder_icon() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/navigation/folder-open.svg"))
        .with_source("embedded")
}

pub fn settings_gear() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/navigation/settings.svg"))
        .with_source("embedded")
}

pub fn skill_icon() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/navigation/skill.svg")).with_source("embedded")
}

pub fn mcp_icon() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/navigation/mcp.svg")).with_source("embedded")
}

pub fn memory_icon() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/navigation/memory.svg")).with_source("embedded")
}

pub fn fast_icon(enabled: bool) -> AssetPath<'static> {
    let path = if enabled {
        embedded_path!("assets/model/fast-on.svg")
    } else {
        embedded_path!("assets/model/fast-off.svg")
    };
    AssetPath::from_path_buf(path).with_source("embedded")
}

pub fn asset_plugin() -> AssetPlugin {
    #[cfg(all(feature = "dev", debug_assertions))]
    {
        use std::path::Path;

        let asset_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/assets");
        if std::env::var_os("BEVY_ASSET_ROOT").is_some_and(|root| Path::new(&root) == asset_root) {
            return AssetPlugin {
                file_path: ".".into(),
                watch_for_changes_override: Some(true),
                ..Default::default()
            };
        }
    }

    AssetPlugin {
        watch_for_changes_override: Some(false),
        ..Default::default()
    }
}
