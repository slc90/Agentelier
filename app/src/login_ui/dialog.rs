use bevy::{
    prelude::*,
    window::{MonitorSelection, RequestRedraw, WindowClosing, WindowPosition},
};
use bevy_widgetry::{
    text::WidgetryText,
    window::{
        WidgetryModalWindow, WidgetryWindowBackground, WidgetryWindowControlsConfig,
        WidgetryWindowTitle, owned_widgetry_window, widgetry_window_target,
    },
};

#[derive(Component, Clone, Copy)]
pub(super) enum Closing {
    Requested,
    Notified,
}

pub(super) fn finish_closing(world: &mut World) {
    let windows: Vec<_> = world
        .query::<(Entity, &Closing)>()
        .iter(world)
        .map(|(window, phase)| (window, *phase))
        .collect();
    for (root, phase) in windows {
        // The render world needs one extraction to release the DX12 surface before the native window is destroyed.
        if matches!(phase, Closing::Requested)
            && let Some(window) = widgetry_window_target(world, root)
            && world.get::<Window>(window).is_some()
        {
            world.write_message(WindowClosing { window });
            world.entity_mut(root).insert(Closing::Notified);
            world.write_message(RequestRedraw);
        } else {
            world.entity_mut(root).despawn();
        }
    }
}

pub(super) fn modal(
    parent: Entity,
    title: &'static str,
    resolution: (u32, u32),
    body: impl SceneList,
) -> impl Scene {
    bsn! {
        template(move |_| Ok(WidgetryModalWindow { parent }))
        @owned_widgetry_window(
            Window {
                title: title.into(),
                resolution: resolution.into(),
                position: WindowPosition::Centered(MonitorSelection::Current),
                resizable: false,
                ..default()
            },
            WidgetryWindowControlsConfig {
                minimize_visible: false, maximize_visible: false, close_visible: true, resizable: false
            },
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
