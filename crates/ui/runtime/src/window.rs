use bevy::{
    diagnostic::{FrameCount, update_frame_count},
    prelude::*,
    window::{CursorSystems, EnabledButtons, ExitSystems, RequestRedraw, WindowClosing},
};
use bevy_widgetry::window::{WidgetryWindowControlsConfig, widgetry_window_target};
use tracing::debug;

pub const FIXED_WINDOW_CONTROLS: WidgetryWindowControlsConfig = WidgetryWindowControlsConfig {
    resizable: false,
    double_click_maximize: false,
    minimize_visible: false,
    maximize_visible: false,
    close_visible: true,
};

pub fn fixed_window(mut window: Window) -> Window {
    window.resizable = FIXED_WINDOW_CONTROLS.resizable;
    window.enabled_buttons = EnabledButtons {
        minimize: false,
        maximize: false,
        close: true,
    };
    window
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
