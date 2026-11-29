use bevy::{
    asset::{AssetPath, AssetPlugin, embedded_asset, embedded_path, load_embedded_asset},
    prelude::*,
};

pub(super) fn install(app: &mut App) {
    embedded_asset!(app, "assets/backgrounds/main-window-background.png");
    embedded_asset!(app, "assets/backgrounds/window-background.wesl");
    embedded_asset!(app, "assets/avatars/user.svg");
    embedded_asset!(app, "assets/navigation/settings.svg");
}

pub(super) fn main_window_background(server: &AssetServer) -> Handle<Image> {
    load_embedded_asset!(server, "assets/backgrounds/main-window-background.png")
}

pub(super) fn window_background_shader() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/backgrounds/window-background.wesl"))
        .with_source("embedded")
}

pub(super) fn user_avatar() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/avatars/user.svg")).with_source("embedded")
}

pub(super) fn settings_gear() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("assets/navigation/settings.svg"))
        .with_source("embedded")
}

pub(super) fn asset_plugin() -> AssetPlugin {
    #[cfg(all(feature = "dev", debug_assertions))]
    {
        use std::path::Path;

        let asset_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/assets");
        if std::env::var_os("BEVY_ASSET_ROOT").is_some_and(|root| Path::new(&root) == asset_root) {
            return AssetPlugin {
                file_path: ".".into(),
                watch_for_changes_override: Some(true),
                ..AssetPlugin::default()
            };
        }
    }

    AssetPlugin {
        watch_for_changes_override: Some(false),
        ..AssetPlugin::default()
    }
}
