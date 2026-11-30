#[cfg(feature = "brp")]
use agentelier_ui_runtime::brp::{BrpEntity, BrpError, Request, register_method};
use agentelier_ui_runtime::{AgentHost, AgentHostSystems};
#[cfg(feature = "brp")]
use bevy::{ecs::hierarchy::ChildOf, ui_widgets::Button};
use bevy::{
    prelude::*,
    window::{PrimaryWindow, RequestRedraw, WindowCloseRequested},
    winit::WINIT_WINDOWS,
};
#[cfg(feature = "brp")]
use bevy_widgetry::icon::WidgetryIcon;
use bevy_widgetry::{
    tray::WidgetryTrayClick,
    window::{WidgetryModalWindow, widgetry_window_target},
};
#[cfg(feature = "brp")]
use bevy_widgetry_asset::BuiltinIcon;
use tracing::info;
use winit::platform::windows::WindowExtWindows;

#[derive(Resource, Default)]
struct HiddenMainWindow(Option<Entity>);

#[cfg(feature = "brp")]
#[derive(Message)]
struct RestoreMainWindow;

pub(crate) fn install(app: &mut App) {
    app.init_resource::<HiddenMainWindow>().add_systems(
        Update,
        (hide_on_close, restore_on_request)
            .chain()
            .after(AgentHostSystems),
    );
    #[cfg(feature = "brp")]
    {
        app.add_message::<RestoreMainWindow>();
        register_method(
            app,
            "main_window_close",
            "Send the main window a close request to hide it in the system tray.",
            request_close,
        );
        register_method(
            app,
            "main_window_restore",
            "Restore the main window after it was hidden in the system tray.",
            request_restore,
        );
    }
}

fn hide_on_close(
    mut closes: MessageReader<WindowCloseRequested>,
    mut primary: Query<(Entity, &mut Window), With<PrimaryWindow>>,
    host: Res<AgentHost>,
    mut hidden: ResMut<HiddenMainWindow>,
) {
    let Ok((entity, mut window)) = primary.single_mut() else {
        closes.clear();
        return;
    };
    let requested = closes.read().any(|close| close.window == entity);
    closes.clear();
    if requested && window.visible && !host.is_closing() {
        window.visible = false;
        hidden.0 = Some(entity);
        info!(window = %entity, "主窗口已隐藏到系统托盘");
    }
}

fn restore_on_request(
    mut clicks: MessageReader<WidgetryTrayClick>,
    #[cfg(feature = "brp")] mut requests: MessageReader<RestoreMainWindow>,
    mut commands: Commands,
) {
    let restore = !clicks.is_empty();
    clicks.clear();
    #[cfg(feature = "brp")]
    let restore = {
        let requested = !requests.is_empty();
        requests.clear();
        restore || requested
    };
    if restore {
        commands.queue(restore_main_window);
    }
}

fn restore_main_window(world: &mut World) {
    if world.resource::<AgentHost>().is_closing() {
        return;
    }
    let Some(entity) = world.resource_mut::<HiddenMainWindow>().0.take() else {
        return;
    };
    if world.get::<PrimaryWindow>(entity).is_none() {
        return;
    }
    let Some(mut window) = world.get_mut::<Window>(entity) else {
        return;
    };
    if window.visible {
        return;
    }
    window.visible = true;
    let mut modals = world.query::<(Entity, &WidgetryModalWindow)>();
    let focus_requested = WINIT_WINDOWS.with_borrow(|windows| {
        let native = windows.get_window(entity).unwrap_or_else(|| {
            panic!("Cannot restore primary window {entity} without its native window")
        });
        let modal_active = modals.iter(world).any(|(root, modal)| {
            modal.parent == entity
                && widgetry_window_target(world, root).is_some_and(|target| {
                    world
                        .get::<Window>(target)
                        .is_some_and(|window| window.visible)
                        && windows.get_window(target).is_some()
                })
        });
        if modal_active {
            // Winit shows an existing window with SW_SHOW, which can activate it.
            // Keep the main window ineligible for activation while making it visible.
            native.set_enable(false);
            native.set_visible(true);
            native.set_enable(true);
        } else {
            native.set_visible(true);
            native.focus_window();
        }
        !modal_active
    });
    world.write_message(RequestRedraw);
    info!(window = %entity, focus_requested, "已从系统托盘恢复主窗口");
}

#[cfg(feature = "brp")]
pub(crate) fn register_close_button(world: &mut World, root: Entity) {
    let close_icon = BuiltinIcon::WindowClose.path();
    let button = world
        .query::<(&WidgetryIcon, &ChildOf)>()
        .iter(world)
        .filter(|(icon, _)| icon.path() == Some(&close_icon))
        .map(|(_, parent)| parent.parent())
        .find(|&button| {
            world.get::<Button>(button).is_some()
                && std::iter::successors(Some(button), |&entity| {
                    world.get::<ChildOf>(entity).map(ChildOf::parent)
                })
                .any(|entity| entity == root)
        })
        .unwrap_or_else(|| panic!("Main window {root} has no Widgetry close button"));
    world
        .entity_mut(button)
        .insert(BrpEntity::new("main", "window.close"));
}

#[cfg(feature = "brp")]
fn request_close(
    In(params): Request,
    host: Res<AgentHost>,
    primary: Query<(Entity, &Window), With<PrimaryWindow>>,
    mut closes: MessageWriter<WindowCloseRequested>,
) -> Result<bool, BrpError> {
    params?;
    let Ok((entity, window)) = primary.single() else {
        return Ok(false);
    };
    if host.is_closing() || !window.visible {
        return Ok(false);
    }
    closes.write(WindowCloseRequested { window: entity });
    Ok(true)
}

#[cfg(feature = "brp")]
fn request_restore(
    In(params): Request,
    host: Res<AgentHost>,
    hidden: Res<HiddenMainWindow>,
    primary: Query<&Window, With<PrimaryWindow>>,
    mut restores: MessageWriter<RestoreMainWindow>,
) -> Result<bool, BrpError> {
    params?;
    let Some(entity) = hidden.0 else {
        return Ok(false);
    };
    if host.is_closing() || !primary.get(entity).is_ok_and(|window| !window.visible) {
        return Ok(false);
    }
    restores.write(RestoreMainWindow);
    Ok(true)
}
