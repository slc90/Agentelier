use bevy::{prelude::*, window::RawHandleWrapper, winit::WINIT_WINDOWS};
use winit::raw_window_handle::RawWindowHandle;
use winsafe::{DwmAttr, HWND, HwndPlace, POINT, SIZE, co};

fn handle(world: &World, entity: Entity) -> HWND {
    let raw = world
        .get::<RawHandleWrapper>(entity)
        .unwrap_or_else(|| panic!("Missing native window {entity}"));
    let RawWindowHandle::Win32(raw) = raw.get_window_handle() else {
        panic!("Unexpected native window handle on {entity}");
    };
    let mut found = None;
    winsafe::EnumWindows(|handle| {
        if handle.ptr() as isize == raw.hwnd.get() {
            found = Some(handle);
        }
        true
    })
    .unwrap_or_else(|error| panic!("Could not locate native window {entity}: {error}"));
    found.unwrap_or_else(|| panic!("Could not resolve native window {entity}"))
}

pub(super) fn focus(entity: Entity) {
    WINIT_WINDOWS.with_borrow(|windows| {
        windows
            .get_window(entity)
            .unwrap_or_else(|| panic!("Missing startup window {entity}"))
            .focus_window();
    });
}

pub(crate) enum Placement {
    BehindSplash(Entity),
    Foreground,
    Background,
}

pub(crate) fn show(world: &mut World, main: Entity, placement: Placement) {
    let window = handle(world, main);
    window.EnableWindow(false);
    window
        .DwmSetWindowAttribute(DwmAttr::TransitionsForceDisabled(true))
        .unwrap_or_else(|error| panic!("Could not disable main window show transition: {error}"));
    let place = || {
        let after = match placement {
            Placement::BehindSplash(splash) => HwndPlace::Hwnd(handle(world, splash)),
            Placement::Foreground => HwndPlace::Place(co::HWND_PLACE::TOP),
            Placement::Background => HwndPlace::Place(co::HWND_PLACE::BOTTOM),
        };
        window
            .SetWindowPos(
                after,
                POINT::default(),
                SIZE::default(),
                co::SWP::NOMOVE | co::SWP::NOSIZE | co::SWP::NOACTIVATE | co::SWP::SHOWWINDOW,
            )
            .unwrap_or_else(|error| panic!("Could not show window {main}: {error}"))
    };
    place();
    // Cache visibility in Winit now, then restore the explicit Z order before extraction.
    WINIT_WINDOWS.with_borrow(|windows| {
        windows
            .get_window(main)
            .unwrap_or_else(|| panic!("Missing window {main}"))
            .set_visible(true);
    });
    place();
    // The first Winit visibility update rewrites the native window style.
    window.EnableWindow(false);
    world
        .get_mut::<Window>(main)
        .unwrap_or_else(|| panic!("Missing window {main}"))
        .visible = true;
}

pub(super) fn verify_overlap(world: &World, main: Entity, splash: Entity) -> bool {
    let window = handle(world, main);
    let front = handle(world, splash);
    assert!(
        window.IsWindowVisible() && front.IsWindowVisible(),
        "Both startup windows must be visible during reveal"
    );
    assert!(
        !window.IsWindowEnabled(),
        "Main window received input before Splash handoff"
    );
    let mut current = front.GetWindow(co::GW::HWNDNEXT);
    while let Ok(candidate) = current {
        if candidate == window {
            return HWND::GetForegroundWindow() == Some(front);
        }
        current = candidate.GetWindow(co::GW::HWNDNEXT);
    }
    panic!("Main window is not positioned behind the Splash");
}

pub(crate) fn enable_after_show(world: &World, main: Entity) {
    let window = handle(world, main);
    window.EnableWindow(true);
    window
        .DwmSetWindowAttribute(DwmAttr::TransitionsForceDisabled(false))
        .unwrap_or_else(|error| panic!("Could not restore main window transitions: {error}"));
}
