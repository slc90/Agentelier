use bevy::asset::AssetPlugin;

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
