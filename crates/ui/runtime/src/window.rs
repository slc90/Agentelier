mod folder_picker;

pub use folder_picker::open_folder_picker;

use bevy::{
    diagnostic::{FrameCount, update_frame_count},
    prelude::*,
    window::{
        CursorSystems, EnabledButtons, ExitSystems, MonitorSelection, RequestRedraw, WindowClosing,
        WindowPosition,
    },
};
use bevy_widgetry::{
    text::WidgetryText,
    window::{
        WidgetryModalWindow, WidgetryWindowBackground, WidgetryWindowControlsConfig,
        WidgetryWindowTitle, owned_widgetry_window, widgetry_window_target,
    },
};
use tracing::debug;

#[derive(Component, Clone, Default)]
pub struct OnDemandWindow;

pub const FIXED_WINDOW_CONTROLS: WidgetryWindowControlsConfig = WidgetryWindowControlsConfig {
    resizable: false,
    double_click_maximize: false,
    minimize_visible: false,
    maximize_visible: false,
    close_visible: true,
};

pub fn focus_existing(_world: &World, target: Entity) {
    #[cfg(feature = "brp")]
    if _world.contains_resource::<crate::brp::BackgroundWindows>() {
        return;
    }
    bevy::winit::WINIT_WINDOWS.with_borrow(|windows| {
        if let Some(window) = windows.get_window(target) {
            window.focus_window();
        }
    });
}

pub fn fixed_window(mut window: Window) -> Window {
    window.resizable = FIXED_WINDOW_CONTROLS.resizable;
    window.enabled_buttons = EnabledButtons {
        minimize: false,
        maximize: false,
        close: true,
    };
    window
}

pub fn modal(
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

#[derive(Component, Clone, Copy)]
pub enum WindowClosePhase {
    Requested,
    Notified,
}

#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FinishWindowClosing;

pub struct WindowClosingPlugin;

impl Plugin for WindowClosingPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Last,
            finish_closing
                .in_set(FinishWindowClosing)
                .after(CursorSystems::Update)
                .before(update_frame_count)
                .before(ExitSystems),
        );
    }
}

fn finish_closing(world: &mut World) {
    let roots: Vec<_> = world
        .query::<(Entity, &WindowClosePhase)>()
        .iter(world)
        .map(|(root, phase)| (root, *phase))
        .collect();
    for (root, phase) in roots {
        let frame = world.resource::<FrameCount>().0;
        // The render world needs one extraction to release the DX12 surface before the native window is destroyed.
        if matches!(phase, WindowClosePhase::Requested)
            && let Some(window) = widgetry_window_target(world, root)
            && world.get::<Window>(window).is_some()
        {
            world.write_message(WindowClosing { window });
            debug!(?root, ?window, frame, "已发送独立窗口关闭通知");
            world.entity_mut(root).insert(WindowClosePhase::Notified);
            world.write_message(RequestRedraw);
        } else {
            world.entity_mut(root).despawn();
            debug!(?root, frame, "已移除独立窗口界面");
        }
    }
}
