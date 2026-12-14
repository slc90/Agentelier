use agentelier_ui_runtime::window::OnDemandWindow;
use bevy::{
    camera::NormalizedRenderTarget,
    ecs::entity::EntityHashSet,
    prelude::*,
    render::{
        Extract, ExtractSchedule, Render, RenderApp, RenderSystems,
        camera::{SortedCameras, sort_cameras},
        render_phase::ViewSortedRenderPhases,
        render_resource::PipelineCache,
        sync_world::{MainEntity, MainEntityHashMap, RenderEntity},
        view::{
            ViewTarget,
            window::{ExtractedWindow, screenshot::Screenshot},
        },
    },
    ui_render::{ExtractedUiNodes, render_pass::TransparentUi},
    window::WindowRef,
};

#[derive(Resource, Default)]
struct WindowFrames {
    cameras: EntityHashSet,
    pending: EntityHashSet,
    owners: MainEntityHashMap<Entity>,
    captures: EntityHashSet,
}

pub(crate) fn install(app: &mut App) {
    app.sub_app_mut(RenderApp)
        .init_resource::<WindowFrames>()
        .add_systems(ExtractSchedule, extract)
        .add_systems(
            Render,
            select
                .in_set(RenderSystems::CreateViews)
                .after(sort_cameras),
        )
        .add_systems(
            Render,
            presented
                .after(RenderSystems::Render)
                .before(RenderSystems::Cleanup),
        );
}

fn extract(
    roots: Extract<Query<&UiTargetCamera, With<OnDemandWindow>>>,
    cameras: Extract<Query<RenderEntity>>,
    screenshots: Extract<Query<&Screenshot>>,
    frames: ResMut<WindowFrames>,
) {
    let frames = frames.into_inner();
    frames.cameras.clear();
    for target in &roots {
        if let Ok(camera) = cameras.get(target.0) {
            frames.cameras.insert(camera);
        }
    }
    frames
        .pending
        .retain(|camera| frames.cameras.contains(camera));
    frames.captures.clear();
    for screenshot in &screenshots {
        if let bevy::camera::RenderTarget::Window(WindowRef::Entity(window)) = screenshot.0 {
            frames.captures.insert(window);
        }
    }
}

fn select(
    mut sorted: ResMut<SortedCameras>,
    nodes: Res<ExtractedUiNodes>,
    frames: ResMut<WindowFrames>,
    windows: Query<(&MainEntity, &ExtractedWindow)>,
) {
    let frames = frames.into_inner();
    if frames.cameras.is_empty() {
        frames.owners.clear();
        return;
    }
    // Removed nodes are absent from the current extraction, so invalidate their previous window too.
    for node in &nodes.changed {
        if let Some(old) = frames.owners.remove(node) {
            frames.pending.insert(old);
        }
        if let Some((camera, _)) = nodes.uinodes.get(node)
            && frames.cameras.contains(camera)
        {
            frames.owners.insert(*node, *camera);
            frames.pending.insert(*camera);
        }
    }
    // Both swap-chain acquisition and the camera driver use this frame's sorted list.
    // Keep the main-world camera live for picking, layout and the next UI extraction.
    sorted.0.retain(|camera| {
        if !frames.cameras.contains(&camera.entity) {
            return true;
        }
        let Some(NormalizedRenderTarget::Window(target)) = &camera.target else {
            return true;
        };
        if frames.captures.contains(&target.entity())
            || windows.iter().any(|(entity, window)| {
                entity.id() == target.entity()
                    && (window.needs_initial_present
                        || window.size_changed
                        || window.present_mode_changed)
            })
        {
            frames.pending.insert(camera.entity);
        }
        frames.pending.contains(&camera.entity)
    });
}

fn presented(
    mut frames: ResMut<WindowFrames>,
    views: Query<(&MainEntity, &ViewTarget)>,
    phases: Res<ViewSortedRenderPhases<TransparentUi>>,
    pipelines: Res<PipelineCache>,
) {
    // A newly opened window may present its clear color before its UI pipeline is ready.
    frames.pending.retain(|camera| {
        let Ok((main, view)) = views.get(*camera) else {
            return true;
        };
        !view.needs_present()
            || phases.iter().any(|(id, phase)| {
                id.main_entity == *main
                    && phase
                        .items
                        .values()
                        .any(|item| pipelines.get_render_pipeline(item.pipeline).is_none())
            })
    });
}
