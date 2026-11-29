#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

use bevy::{asset::AssetPlugin, prelude::*};

pub struct AppAssetPlugin;

impl AppAssetPlugin {
    pub fn asset_plugin() -> AssetPlugin {
        #[cfg(all(feature = "hot-reload", debug_assertions))]
        {
            use std::path::Path;

            let asset_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/assets");
            if std::env::var_os("BEVY_ASSET_ROOT")
                .is_some_and(|root| Path::new(&root) == asset_root)
            {
                return AssetPlugin {
                    file_path: ".".into(),
                    watch_for_changes_override: Some(true),
                    ..default()
                };
            }
        }

        AssetPlugin {
            watch_for_changes_override: Some(false),
            ..default()
        }
    }
}

impl Plugin for AppAssetPlugin {
    fn build(&self, _app: &mut App) {}
}
