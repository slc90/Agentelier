use bevy::{
    prelude::*,
    text::{FontAtlasSet, FontCx, TextLayoutInfo},
    time::common_conditions::on_real_timer,
};
use std::{collections::HashSet, time::Duration};

const ATLAS_SWEEP_INTERVAL: Duration = Duration::from_secs(1);

pub(crate) fn install(app: &mut App) {
    // Keep a stable source ID while any layout still owns the system font data.
    app.world_mut()
        .resource_mut::<FontCx>()
        .source_cache
        .make_shared();
    app.add_systems(
        Last,
        release_unused_atlases.run_if(on_real_timer(ATLAS_SWEEP_INTERVAL)),
    );
}

fn release_unused_atlases(
    mut atlases: ResMut<FontAtlasSet>,
    fonts: Res<Assets<Font>>,
    layouts: Query<&TextLayoutInfo>,
) {
    // Bevy keys atlases by blob ID. Reloading an evicted fallback font gets a new ID.
    let asset_fonts: HashSet<_> = fonts
        .iter()
        .map(|(_, font)| font.data.id() as u32)
        .collect();
    if atlases.keys().all(|key| asset_fonts.contains(&key.id)) {
        return;
    }

    // Glyphs hold only image IDs. Include hidden layouts and every window before
    // dropping the atlas handles that keep their textures alive.
    let used: HashSet<_> = layouts
        .iter()
        .flat_map(|layout| &layout.glyphs)
        .map(|glyph| glyph.atlas_info.texture)
        .collect();
    atlases.retain(|key, pages| {
        asset_fonts.contains(&key.id) || pages.iter().any(|page| used.contains(&page.texture.id()))
    });
}
