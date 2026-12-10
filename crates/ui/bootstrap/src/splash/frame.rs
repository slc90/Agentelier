use bevy::{
    camera::{CameraOutputMode, NormalizedRenderTarget},
    prelude::*,
    render::{
        Extract, ExtractSchedule, Render, RenderApp, RenderSystems,
        camera::ExtractedCamera,
        render_phase::ViewSortedRenderPhases,
        render_resource::PipelineCache,
        sync_world::MainEntity,
        view::{ViewTarget, window::ExtractedWindow},
    },
    ui_render::render_pass::TransparentUi,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Resource, Clone)]
struct FrameRequest {
    window: Entity,
    camera: Entity,
    root: Entity,
    size: UVec2,
    scale: f32,
    visible: bool,
    presented: Arc<AtomicBool>,
}

impl FrameRequest {
    fn matches(&self, window: &Window) -> bool {
        self.size == window.physical_size()
            && self.scale == window.scale_factor()
            && self.visible == window.visible
    }
}

pub(super) fn ready(world: &mut World, window: Entity, root: Entity) -> bool {
    let target = world
        .get::<Window>(window)
        .unwrap_or_else(|| panic!("Missing startup frame window {window}"));
    if let Some(request) = world.get_resource::<FrameRequest>()
        && request.window == window
        && request.matches(target)
    {
        return request.presented.load(Ordering::Acquire);
    }
    let camera = world
        .get::<UiTargetCamera>(root)
        .unwrap_or_else(|| panic!("Missing startup frame camera on {root}"))
        .0;
    world.insert_resource(FrameRequest {
        window,
        camera,
        root,
        size: target.physical_size(),
        scale: target.scale_factor(),
        visible: target.visible,
        presented: Arc::new(AtomicBool::new(false)),
    });
    false
}

pub(super) fn clear(world: &mut World) {
    world.remove_resource::<FrameRequest>();
}

#[derive(Resource, Default)]
struct PendingFrame {
    request: Option<FrameRequest>,
    acquired: bool,
}

pub(super) fn install(app: &mut App) {
    app.sub_app_mut(RenderApp)
        .init_resource::<PendingFrame>()
        .add_systems(ExtractSchedule, extract)
        .add_systems(
            Render,
            acquired
                .after(RenderSystems::Prepare)
                .before(RenderSystems::Render),
        )
        .add_systems(
            Render,
            presented
                .after(RenderSystems::Render)
                .before(RenderSystems::Cleanup),
        );
}

fn extract(
    request: Extract<Option<Res<FrameRequest>>>,
    windows: Extract<Query<&Window>>,
    mut pending: ResMut<PendingFrame>,
) {
    pending.acquired = false;
    pending.request = request
        .as_deref()
        .filter(|request| {
            !request.presented.load(Ordering::Acquire)
                && windows
                    .get(request.window)
                    .is_ok_and(|window| request.matches(window))
        })
        .cloned();
}

fn acquired(windows: Query<(&MainEntity, &ExtractedWindow)>, mut pending: ResMut<PendingFrame>) {
    pending.acquired = pending.request.as_ref().is_some_and(|request| {
        windows.iter().any(|(entity, window)| {
            entity.id() == request.window
                && window.swap_chain_texture.is_some()
                && UVec2::new(window.physical_width, window.physical_height) == request.size
        })
    });
}

fn presented(
    pending: Res<PendingFrame>,
    windows: Query<(&MainEntity, &ExtractedWindow)>,
    cameras: Query<(&MainEntity, &ViewTarget, &ExtractedCamera)>,
    phases: Res<ViewSortedRenderPhases<TransparentUi>>,
    pipelines: Res<PipelineCache>,
) {
    let Some(request) = pending.request.as_ref().filter(|_| pending.acquired) else {
        return;
    };
    let consumed = windows.iter().any(|(entity, window)| {
        entity.id() == request.window && window.swap_chain_texture.is_none()
    });
    let written = cameras.iter().any(|(entity, view, camera)| {
        entity.id() == request.camera && view.needs_present()
            && matches!(camera.output_mode, CameraOutputMode::Write { .. })
            && matches!(camera.target, Some(NormalizedRenderTarget::Window(target)) if target.entity() == request.window)
            && camera.physical_target_size == Some(request.size)
    });
    let drew_workspace = phases.iter().any(|(view, phase)| {
        view.main_entity.id() == request.camera
            && phase.items.values().any(|item| {
                item.entity.1.id() == request.root
                    && !item.batch_range.is_empty()
                    && pipelines.get_render_pipeline(item.pipeline).is_some()
            })
    });
    if consumed && written && drew_workspace {
        winsafe::DwmFlush().unwrap_or_else(|error| {
            panic!(
                "Failed to confirm startup frame for {}: {error}",
                request.window
            )
        });
        request.presented.store(true, Ordering::Release);
    }
}
