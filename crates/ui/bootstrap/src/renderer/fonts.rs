use bevy::{
    prelude::*,
    text::{FontSource, detect_text_needs_rerender},
};
use bevy_widgetry_asset::BuiltinFont;
use bevy_widgetry_core::ui::WidgetryUiSystems;

#[derive(Resource)]
struct UiFonts {
    primary: Handle<Font>,
    widgetry: FontSource,
    stack: FontSource,
}

pub(crate) fn install(app: &mut App) {
    let server = app.world().resource::<AssetServer>();
    let primary = server.load(BuiltinFont::Default.path());
    let emoji = server.load(BuiltinFont::Emoji.path());
    let symbols = server.load(agentelier_ui_assets::symbols_font());
    let widgetry = FontSource::list([
        FontSource::Handle(primary.clone()),
        FontSource::Handle(emoji.clone()),
    ]);
    let stack = FontSource::list([
        FontSource::Handle(primary.clone()),
        FontSource::family("Segoe UI Emoji"),
        FontSource::Handle(emoji),
        FontSource::Handle(symbols),
        FontSource::family("Segoe UI Symbol"),
        FontSource::family("Microsoft YaHei"),
        FontSource::family("SimSun-ExtB"),
        FontSource::family("SimSun-ExtG"),
    ]);
    app.insert_resource(UiFonts {
        primary,
        widgetry,
        stack,
    })
    .add_systems(
        PostUpdate,
        apply_fallbacks
            .after(WidgetryUiSystems::Materialize)
            .before(detect_text_needs_rerender),
    );
}

fn apply_fallbacks(fonts: Res<UiFonts>, mut texts: Query<&mut TextFont, Changed<TextFont>>) {
    for mut text in &mut texts {
        // Markdown selects the primary face directly; widgets may already include emoji.
        if text.font == FontSource::default()
            || text.font == fonts.widgetry
            || matches!(&text.font, FontSource::Handle(handle) if handle == &fonts.primary)
        {
            text.font = fonts.stack.clone();
        }
    }
}
