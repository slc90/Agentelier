use super::{
    MainWorkspace, block_workspace_input, frame, native, unblock_workspace_input, workspace_visible,
};
use bevy::{
    prelude::*,
    ui::UiSystems,
    window::{PrimaryWindow, RequestRedraw},
};
use tracing::debug;

#[derive(Resource)]
pub(super) struct DirectStartup {
    main: Entity,
    main_root: Entity,
    input_barrier: Entity,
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
    world.insert_resource(DirectStartup {
        main,
        main_root,
        input_barrier,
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
    if !frame::ready(world, main, root) {
        world.write_message(RequestRedraw);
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
        world.write_message(RequestRedraw);
        return;
    }
    let startup = world
        .remove_resource::<DirectStartup>()
        .unwrap_or_else(|| panic!("Missing direct startup state for {main}"));
    native::enable_main(world, main);
    if !start_in_background {
        native::focus(main);
    }
    unblock_workspace_input(world, startup.input_barrier);
    frame::clear(world);
    debug!(?main, "主窗口首帧已直接显示，交付主窗口交互");
}
