use bevy::{prelude::*, window::RawHandleWrapper};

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
