use super::{
    MainWorkspace, block_workspace_input, frame, native, unblock_workspace_input, workspace_visible,
};
use bevy::{prelude::*, ui::UiSystems, window::PrimaryWindow, winit::WinitSettings};
use std::mem;
use tracing::debug;

#[derive(Resource)]
pub(super) struct DirectStartup {
    main: Entity,
    main_root: Entity,
    input_barrier: Entity,
    previous_winit_settings: WinitSettings,
    start_in_background: bool,
}

pub(super) fn install(app: &mut App, start_in_background: bool) {
    app.add_systems(
        PostUpdate,
        (
            (move |world: &mut World| start(world, start_in_background)).run_if(run_once),
            present,
        )
            .chain()
            .after(UiSystems::Layout),
    );
}

fn start(world: &mut World, start_in_background: bool) -> Result {
    let main = world
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .single(world)
        .unwrap_or_else(|error| panic!("Missing direct startup window: {error}"));
    let main_root = world
        .query_filtered::<Entity, With<MainWorkspace>>()
        .single(world)
        .unwrap_or_else(|error| panic!("Missing direct startup workspace: {error}"));
    let input_barrier = block_workspace_input(world, main_root)?;
    // A hidden Win32 window cannot reliably wake the reactive event loop with a redraw request.
    let previous_winit_settings = mem::replace(
        &mut *world.resource_mut::<WinitSettings>(),
        WinitSettings::continuous(),
    );
    world.insert_resource(DirectStartup {
        main,
        main_root,
        input_barrier,
        previous_winit_settings,
        start_in_background,
    });
    debug!(?main, "全局配置已跳过启动演出，等待主窗口首帧");
    Ok(())
}

fn present(world: &mut World) {
    let Some(startup) = world.get_resource::<DirectStartup>() else {
        return;
    };
    let (main, root, start_in_background) =
        (startup.main, startup.main_root, startup.start_in_background);
    let workspace = world
        .get::<MainWorkspace>(root)
        .unwrap_or_else(|| panic!("Missing direct startup workspace: {root}"));
    if !workspace.loaded(world.resource::<AssetServer>()) {
        return;
    }
    if !frame::ready(world, main, root) {
        return;
    }
    if !workspace_visible(world, main) {
        let placement = if start_in_background {
            native::Placement::Background
        } else {
            native::Placement::Foreground
        };
        native::show(world, main, placement);
        frame::ready(world, main, root);
        debug!(?main, "主窗口已直接显示，等待可见首帧");
        return;
    }
    let startup = world
        .remove_resource::<DirectStartup>()
        .unwrap_or_else(|| panic!("Missing direct startup state for {main}"));
    native::enable_after_show(world, main);
    if !start_in_background {
        native::focus(main);
    }
    unblock_workspace_input(world, startup.input_barrier);
    frame::clear(world);
    world.insert_resource(startup.previous_winit_settings);
    debug!(?main, "主窗口首帧已直接显示，交付主窗口交互");
}
