use bevy_app::App;
use bevy_asset::{AssetPath, embedded_asset, embedded_path};

pub(super) fn install(app: &mut App) {
    embedded_asset!(app, "assets/avatars/assistant.png");
    embedded_asset!(app, "assets/assistant/hide.png");
    embedded_asset!(app, "assets/assistant/reply-motion.png");
    embedded_asset!(app, "assets/assistant/reply-motion.assistant-animation");
    embedded_asset!(app, "assets/assistant/failure-motion.png");
    embedded_asset!(app, "assets/assistant/failure-motion.assistant-animation");
    embedded_asset!(app, "assets/assistant/compaction-motion.png");
    embedded_asset!(app, "assets/assistant/tool-motion.png");
    embedded_asset!(app, "assets/assistant/tool-motion.assistant-animation");
    embedded_asset!(app, "assets/assistant/reconnect-signal.png");
    embedded_asset!(app, "assets/assistant/reconnect-signal.assistant-animation");
    embedded_asset!(
        app,
        "assets/assistant/compaction-motion.assistant-animation"
    );
}

pub fn hide_portrait() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/assistant/hide.png")).with_source("embedded")
}

pub fn assistant_avatar() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/avatars/assistant.png")).with_source("embedded")
}

pub fn assistant_reply_atlas() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/assistant/reply-motion.png"))
        .with_source("embedded")
}

pub fn assistant_reply_motion() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!(
        "assets/assistant/reply-motion.assistant-animation"
    ))
    .with_source("embedded")
}

pub fn assistant_failure_atlas() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/assistant/failure-motion.png"))
        .with_source("embedded")
}

pub fn assistant_failure_motion() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!(
        "assets/assistant/failure-motion.assistant-animation"
    ))
    .with_source("embedded")
}

pub fn assistant_compaction_atlas() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/assistant/compaction-motion.png"))
        .with_source("embedded")
}

pub fn assistant_compaction_motion() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!(
        "assets/assistant/compaction-motion.assistant-animation"
    ))
    .with_source("embedded")
}

pub fn assistant_tool_atlas() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/assistant/tool-motion.png"))
        .with_source("embedded")
}

pub fn assistant_tool_motion() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!(
        "assets/assistant/tool-motion.assistant-animation"
    ))
    .with_source("embedded")
}

pub fn assistant_reconnect_atlas() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/assistant/reconnect-signal.png"))
        .with_source("embedded")
}

pub fn assistant_reconnect_motion() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!(
        "assets/assistant/reconnect-signal.assistant-animation"
    ))
    .with_source("embedded")
}
