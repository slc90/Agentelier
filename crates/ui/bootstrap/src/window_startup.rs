use crate::splash::native;
use agentelier_ui_runtime::brp::{BackgroundWindows, PendingBackgroundShow};
use bevy::{
    prelude::*,
    window::{PrimaryWindow, RawHandleWrapper},
};

pub(crate) fn install(app: &mut App) -> bool {
    app.insert_resource(BackgroundWindows)
        .add_observer(defer_auxiliary)
        .add_systems(
            PreUpdate,
            show_pending.run_if(any_with_component::<PendingBackgroundShow>),
        );
    !std::env::var_os("BRP_EXTRAS_WINDOW_FOCUSED").is_some_and(|value| value == "true")
}

fn defer_auxiliary(
    event: On<Add<Window>>,
    mut windows: Query<&mut Window, Without<PrimaryWindow>>,
    mut commands: Commands,
) {
    let Ok(mut window) = windows.get_mut(event.entity) else {
        return;
    };
    // Splash owns its hidden window until its first complete frame.
    if window.visible {
        window.visible = false;
        window.focused = false;
        commands.entity(event.entity).insert(PendingBackgroundShow);
    }
}

fn show_pending(world: &mut World) {
    let ready = world
        .query_filtered::<Entity, (With<PendingBackgroundShow>, With<RawHandleWrapper>)>()
        .iter(world)
        .collect::<Vec<_>>();
    for entity in ready {
        native::show(world, entity, native::Placement::Background);
        native::enable_after_show(world, entity);
        world.entity_mut(entity).remove::<PendingBackgroundShow>();
        world.write_message(bevy::window::RequestRedraw);
        tracing::debug!(%entity, "已在后台显示调试窗口");
    }
}

#[derive(serde::Serialize, schemars::JsonSchema)]
struct Placement {
    entity: u64,
    visible: bool,
    focused: bool,
    foreground: bool,
    behind_foreground: Option<bool>,
}

pub(crate) fn register(app: &mut App) {
    use agentelier_ui_runtime::brp::{Request, register_method};
    use winit::raw_window_handle::RawWindowHandle;
    use winsafe::HWND;

    register_method(
        app,
        "window_placement",
        "Check native foreground and stacking order for application windows.",
        |In(params): Request, windows: Query<(Entity, &Window, &RawHandleWrapper)>| {
            params?;
            let front = HWND::GetForegroundWindow();
            let mut order = Vec::new();
            winsafe::EnumWindows(|window| {
                order.push(window);
                true
            })
            .map_err(agentelier_ui_runtime::brp::BrpError::internal)?;
            let foreground = order
                .iter()
                .position(|window| Some(window) == front.as_ref());
            Ok(windows
                .iter()
                .filter_map(|(entity, window, raw)| {
                    let RawWindowHandle::Win32(raw) = raw.get_window_handle() else {
                        unreachable!()
                    };
                    let index = order
                        .iter()
                        .position(|handle| handle.ptr() as isize == raw.hwnd.get())?;
                    Some(Placement {
                        entity: entity.to_bits(),
                        visible: order[index].IsWindowVisible(),
                        focused: window.focused,
                        foreground: Some(index) == foreground,
                        behind_foreground: foreground.map(|position| index > position),
                    })
                })
                .collect::<Vec<_>>())
        },
    );
}
