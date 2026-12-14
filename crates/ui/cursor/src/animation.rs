pub(super) mod drag;

use crate::CursorPlugin;
use agentelier_ui_runtime::diagnostics;
use bevy::{prelude::*, window::SystemCursorIcon};
use bevy_widgetry::cursor::{
    CursorAnimation, CursorAnimationFrame, CursorImageSource, CursorSemantic, CursorStyle,
    WidgetryCursorTheme,
};
use drag::Grip;

use std::time::Duration;

const FRAME_SIDE: u32 = 64;
const COLUMNS: u32 = 8;
const FRAME_TIME: Duration = Duration::from_millis(50);
const SPELL_CENTER: (u16, u16) = (6, 7);
const TEXT_NIB_TIP: (u16, u16) = (2, 2);

pub(super) fn install(
    paths: &CursorPlugin,
    mut commands: Commands,
    server: &AssetServer,
) -> Result {
    // The hotspot is relative to each frame. Unused cells in the last row never play.
    let styles = [
        (
            SystemCursorIcon::Default,
            server.load(paths.point.clone()),
            48u32,
            SPELL_CENTER,
        ),
        (
            SystemCursorIcon::Pointer,
            server.load(paths.clickable.clone()),
            38,
            SPELL_CENTER,
        ),
        (
            SystemCursorIcon::Text,
            server.load(paths.text.clone()),
            52,
            TEXT_NIB_TIP,
        ),
        (
            SystemCursorIcon::Grab,
            Grip::Ready.load(server, &paths.grab),
            drag::FRAMES,
            SPELL_CENTER,
        ),
        (
            SystemCursorIcon::Grabbing,
            Grip::Holding.load(server, &paths.grabbing),
            drag::FRAMES,
            SPELL_CENTER,
        ),
    ]
    .map(|(intent, source, count, hotspot)| {
        let animation = CursorAnimation {
            source: CursorImageSource::Handle(source),
            size: UVec2::new(COLUMNS, count.div_ceil(COLUMNS)) * FRAME_SIDE,
            frames: (0..count)
                .map(|index| {
                    let min = UVec2::new(index % COLUMNS, index / COLUMNS) * FRAME_SIDE;
                    CursorAnimationFrame {
                        rect: URect::from_corners(min, min + UVec2::splat(FRAME_SIDE)),
                        duration: FRAME_TIME,
                    }
                })
                .collect(),
            hotspot,
            fallback: None,
        };
        (
            CursorSemantic::System(intent),
            CursorStyle::Animation(animation),
        )
    });
    let theme = WidgetryCursorTheme::new(styles).map_err(diagnostics::operation)?;
    WidgetryCursorTheme::set(&mut commands, theme);
    Ok(())
}
