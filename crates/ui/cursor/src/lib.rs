#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod animation;
#[cfg(feature = "brp")]
mod brp;

use bevy::{asset::AssetPath, prelude::*};

#[derive(Clone)]
pub struct CursorPlugin {
    pub point: AssetPath<'static>,
    pub clickable: AssetPath<'static>,
    pub text: AssetPath<'static>,
    pub grab: AssetPath<'static>,
    pub grabbing: AssetPath<'static>,
}

impl Plugin for CursorPlugin {
    fn build(&self, app: &mut App) {
        app.register_asset_loader(animation::drag::RingLoader);
        let paths = self.clone();
        app.add_systems(
            Startup,
            move |commands: Commands, server: Res<AssetServer>| {
                animation::install(&paths, commands, &server)
            },
        );
        #[cfg(feature = "brp")]
        brp::register(app);
    }
}
