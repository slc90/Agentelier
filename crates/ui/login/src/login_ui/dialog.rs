use agentelier_ui_runtime::window::{FIXED_WINDOW_CONTROLS, fixed_window};
use bevy::{
    prelude::*,
    window::{MonitorSelection, WindowPosition},
};
use bevy_widgetry::{
    text::WidgetryText,
    window::{
        WidgetryModalWindow, WidgetryWindowBackground, WidgetryWindowTitle, owned_widgetry_window,
    },
};

pub(super) fn modal(
    parent: Entity,
    title: &'static str,
    resolution: (u32, u32),
    body: impl SceneList,
) -> impl Scene {
    bsn! {
        template(move |_| Ok(WidgetryModalWindow { parent }))
        @owned_widgetry_window(
            fixed_window(Window {
                title: title.into(),
                resolution: resolution.into(),
                position: WindowPosition::Centered(MonitorSelection::Current),
                ..default()
            }),
            FIXED_WINDOW_CONTROLS,
            WidgetryWindowBackground::Theme,
            Default::default(),
            bsn_list! {
                WidgetryWindowTitle WidgetryText
                Node { margin: UiRect::left(px(12)) }
                template(|_| Ok(Pickable::IGNORE))
            },
            body
        )
    }
}
