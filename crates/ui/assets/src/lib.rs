#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod assistant;

pub use assistant::{
    assistant_avatar, assistant_compaction_atlas, assistant_compaction_motion,
    assistant_failure_atlas, assistant_failure_motion, assistant_reconnect_atlas,
    assistant_reconnect_motion, assistant_reply_atlas, assistant_reply_motion,
    assistant_tool_atlas, assistant_tool_motion, hide_portrait,
};

use bevy_app::{App, Plugin};
use bevy_asset::{AssetPath, AssetPlugin, embedded_asset, embedded_path};
use bevy_widgetry_window::WindowFailure;

pub const SYSTEM_TRAY_ICON: &[u8] = include_bytes!("assets/system-tray/tray-icon.ico");
pub const POWER_OFF_ICON: &[u8] = include_bytes!("assets/system-tray/power-off.png");
pub const REPLY_MATH_FONT: &[u8] = include_bytes!("assets/fonts/LeteSansMath.otf");

pub fn symbols_font() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/fonts/NotoSansSymbols2-Regular.ttf"))
        .with_source("embedded")
}

pub fn main_window_icon() -> Result<impl Plugin, WindowFailure> {
    bevy_widgetry_window::taskbar_icon!("src/assets/system-tray/window-taskbar-icon.png")
}

pub fn install(app: &mut App) {
    assistant::install(app);
    embedded_asset!(app, "assets/fonts/NotoSansSymbols2-Regular.ttf");
    embedded_asset!(app, "assets/cursors/default.png");
    embedded_asset!(app, "assets/cursors/pointer.png");
    embedded_asset!(app, "assets/cursors/text.png");
    embedded_asset!(app, "assets/cursors/grab.ring.png");
    embedded_asset!(app, "assets/cursors/grabbing.ring.png");
    install_image_editor_icons(app);
    embedded_asset!(app, "assets/backgrounds/main-window-background.png");
    embedded_asset!(app, "assets/live2d/assistant.model3.json");
    embedded_asset!(app, "assets/live2d/assistant.moc3");
    embedded_asset!(app, "assets/live2d/atlas.png");
    embedded_asset!(app, "assets/backgrounds/window-background.wesl");
    embedded_asset!(app, "assets/backgrounds/watercolor.wesl");
    embedded_asset!(app, "assets/backgrounds/splash-background.png");
    embedded_asset!(app, "assets/backgrounds/splash-background.wesl");
    embedded_asset!(app, "assets/backgrounds/splash-glyphs.wesl");
    embedded_asset!(app, "assets/avatars/user.svg");
    embedded_asset!(app, "assets/chat/copy.svg");
    embedded_asset!(app, "assets/chat/bookmark.svg");
    embedded_asset!(app, "assets/chat/canvas3d.wesl");
    embedded_asset!(app, "assets/chat/audio-play.svg");
    embedded_asset!(app, "assets/chat/audio-pause.svg");
    embedded_asset!(app, "assets/navigation/add.svg");
    embedded_asset!(app, "assets/navigation/quill.svg");
    embedded_asset!(app, "assets/navigation/folder-open.svg");
    embedded_asset!(app, "assets/navigation/settings.svg");
    embedded_asset!(app, "assets/navigation/skill.svg");
    embedded_asset!(app, "assets/navigation/mcp.svg");
    embedded_asset!(app, "assets/navigation/memory.svg");
    embedded_asset!(app, "assets/navigation/codex-update.svg");
    embedded_asset!(app, "assets/navigation/task-crystal.svg");
    embedded_asset!(app, "assets/model/fast-on.svg");
    embedded_asset!(app, "assets/model/fast-off.svg");
    embedded_asset!(app, "assets/settings/sunrise.svg");
    embedded_asset!(app, "assets/settings/voice.svg");
    embedded_asset!(app, "assets/settings/microphone.svg");
}

#[derive(Clone, Copy)]
pub enum ImageEditorIcon {
    Pen,
    Comment,
    Background,
    Eraser,
    Resize,
    Select,
    Text,
    Shape,
    Undo,
    Redo,
    Close,
    Square,
    Portrait,
    Story,
    Landscape,
    Wide,
    Circle,
}

impl ImageEditorIcon {
    pub fn path(self) -> AssetPath<'static> {
        let path = match self {
            Self::Pen => embedded_path!("assets/image-editor/pen.svg"),
            Self::Comment => embedded_path!("assets/image-editor/comment.svg"),
            Self::Background => embedded_path!("assets/image-editor/background.svg"),
            Self::Eraser => embedded_path!("assets/image-editor/eraser.svg"),
            Self::Resize => embedded_path!("assets/image-editor/resize.svg"),
            Self::Select => embedded_path!("assets/image-editor/select.svg"),
            Self::Text => embedded_path!("assets/image-editor/text.svg"),
            Self::Shape => embedded_path!("assets/image-editor/shape.svg"),
            Self::Undo => embedded_path!("assets/image-editor/undo.svg"),
            Self::Redo => embedded_path!("assets/image-editor/redo.svg"),
            Self::Close => embedded_path!("assets/image-editor/close.svg"),
            Self::Square => embedded_path!("assets/image-editor/square.svg"),
            Self::Portrait => embedded_path!("assets/image-editor/portrait.svg"),
            Self::Story => embedded_path!("assets/image-editor/story.svg"),
            Self::Landscape => embedded_path!("assets/image-editor/landscape.svg"),
            Self::Wide => embedded_path!("assets/image-editor/wide.svg"),
            Self::Circle => embedded_path!("assets/image-editor/circle.svg"),
        };
        AssetPath::from_path_buf(path).with_source("embedded")
    }
}

fn install_image_editor_icons(app: &mut App) {
    embedded_asset!(app, "assets/image-editor/pen.svg");
    embedded_asset!(app, "assets/image-editor/comment.svg");
    embedded_asset!(app, "assets/image-editor/background.svg");
    embedded_asset!(app, "assets/image-editor/eraser.svg");
    embedded_asset!(app, "assets/image-editor/resize.svg");
    embedded_asset!(app, "assets/image-editor/select.svg");
    embedded_asset!(app, "assets/image-editor/text.svg");
    embedded_asset!(app, "assets/image-editor/shape.svg");
    embedded_asset!(app, "assets/image-editor/undo.svg");
    embedded_asset!(app, "assets/image-editor/redo.svg");
    embedded_asset!(app, "assets/image-editor/close.svg");
    embedded_asset!(app, "assets/image-editor/square.svg");
    embedded_asset!(app, "assets/image-editor/portrait.svg");
    embedded_asset!(app, "assets/image-editor/story.svg");
    embedded_asset!(app, "assets/image-editor/landscape.svg");
    embedded_asset!(app, "assets/image-editor/wide.svg");
    embedded_asset!(app, "assets/image-editor/circle.svg");
}

pub fn default_cursor() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/cursors/default.png")).with_source("embedded")
}

pub fn pointer_cursor() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/cursors/pointer.png")).with_source("embedded")
}

pub fn text_cursor() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/cursors/text.png")).with_source("embedded")
}

pub fn grab_cursor() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/cursors/grab.ring.png")).with_source("embedded")
}

pub fn grabbing_cursor() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/cursors/grabbing.ring.png"))
        .with_source("embedded")
}

pub fn splash_switch_icon() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/settings/sunrise.svg")).with_source("embedded")
}

pub fn microphone_switch_icon() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/settings/microphone.svg"))
        .with_source("embedded")
}

pub fn voice_switch_icon() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/settings/voice.svg")).with_source("embedded")
}

pub fn main_window_background() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!(
        "assets/backgrounds/main-window-background.png"
    ))
    .with_source("embedded")
}

pub fn watercolor_assistant() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/live2d/assistant.model3.json"))
        .with_source("embedded")
}

pub fn canvas3d_shader() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/chat/canvas3d.wesl")).with_source("embedded")
}

pub fn watercolor_shader() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/backgrounds/watercolor.wesl"))
        .with_source("embedded")
}

pub fn window_background_shader() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/backgrounds/window-background.wesl"))
        .with_source("embedded")
}

pub fn splash_background() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/backgrounds/splash-background.png"))
        .with_source("embedded")
}

pub fn splash_background_shader() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/backgrounds/splash-background.wesl"))
        .with_source("embedded")
}

pub fn splash_glyph_shader() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/backgrounds/splash-glyphs.wesl"))
        .with_source("embedded")
}

pub fn user_avatar() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/avatars/user.svg")).with_source("embedded")
}

pub fn bookmark() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/chat/bookmark.svg")).with_source("embedded")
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

pub fn quill_icon() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/navigation/quill.svg")).with_source("embedded")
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

pub fn codex_update_icon() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/navigation/codex-update.svg"))
        .with_source("embedded")
}

pub fn task_crystal() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/navigation/task-crystal.svg"))
        .with_source("embedded")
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
