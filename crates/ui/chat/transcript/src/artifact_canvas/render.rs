use bevy::{
    camera::visibility::VisibilitySystems,
    math::Affine2,
    prelude::*,
    render::{
        Render, RenderApp, RenderSystems,
        camera::ExtractedCamera,
        extract_component::{ExtractComponent, ExtractComponentPlugin},
        render_resource::PipelineCache,
        view::ViewTarget,
    },
    ui::{
        CalculatedClip, ComputedUiRenderTargetInfo, UiGlobalTransform, UiSystems,
        widget::ViewportNode,
    },
    winit::{EventLoopProxyWrapper, WinitUserEvent},
};
use bevy_widgetry_core::offscreen::OffscreenUpdate;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

#[derive(Component)]
pub(crate) struct CanvasRedraw {
    frame: CanvasFrame,
    surface: Option<(Entity, UVec2)>,
    visible: bool,
}

impl Default for CanvasRedraw {
    fn default() -> Self {
        Self {
            frame: CanvasFrame {
                revision: 1,
                rendered: Arc::default(),
            },
            surface: None,
            visible: false,
        }
    }
}

impl CanvasRedraw {
    pub(crate) fn mark(world: &mut World, view: Entity) {
        world
            .get_mut::<Self>(view)
            .unwrap_or_else(|| panic!("Missing redraw state of reply canvas at {view}"))
            .invalidate();
    }

    fn invalidate(&mut self) {
        self.frame.revision += 1;
    }

    fn pending(&self) -> bool {
        self.frame.revision != self.frame.rendered.load(Ordering::Acquire)
    }

    #[cfg(feature = "brp")]
    pub(crate) fn status(&self) -> CanvasRenderState {
        CanvasRenderState {
            visible: self.visible,
            revision: self.frame.revision,
            rendered_revision: self.frame.rendered.load(Ordering::Acquire),
        }
    }
}

#[cfg(feature = "brp")]
#[derive(serde::Serialize, schemars::JsonSchema)]
pub(crate) struct CanvasRenderState {
    visible: bool,
    revision: u64,
    rendered_revision: u64,
}

#[derive(Component, Clone, ExtractComponent)]
#[extract_app(RenderApp)]
struct CanvasFrame {
    revision: u64,
    rendered: Arc<AtomicU64>,
}

#[derive(Resource)]
struct PipelineWake(Box<dyn Fn() + Send + Sync>);

pub(super) fn install(app: &mut App) {
    app.add_plugins(ExtractComponentPlugin::<CanvasFrame>::default())
        .add_systems(
            PostUpdate,
            activate_pending_views
                .after(OffscreenUpdate)
                .after(UiSystems::PostLayout)
                .before(VisibilitySystems::CheckVisibility),
        );
    let proxy = app
        .world()
        .get_resource::<EventLoopProxyWrapper>()
        .map(|proxy| (**proxy).clone());
    if let Some(render) = app.get_sub_app_mut(RenderApp) {
        if let Some(proxy) = proxy {
            render.insert_resource(PipelineWake(Box::new(move || {
                let _delivery = proxy.send_event(WinitUserEvent::WakeUp);
            })));
        }
        render.add_systems(Render, finish_frames.in_set(RenderSystems::Cleanup));
    }
}

fn activate_pending_views(
    mut views: Query<(
        &ViewportNode,
        &ComputedNode,
        &UiGlobalTransform,
        &ComputedUiRenderTargetInfo,
        Option<&CalculatedClip>,
        &mut CanvasRedraw,
    )>,
    mut cameras: Query<(&mut Camera, Option<&CanvasFrame>)>,
    mut commands: Commands,
) {
    for (view, node, transform, target, clip, mut redraw) in &mut views {
        let Some(entity) = view.camera else { continue };
        let Ok((mut camera, submitted)) = cameras.get_mut(entity) else {
            continue;
        };
        let surface = (entity, node.size().as_uvec2());
        if redraw.surface != Some(surface) {
            redraw.surface = Some(surface);
            redraw.invalidate();
        }
        // Widgetry has already checked the viewport's inherited visibility and size.
        let visible = camera.is_active
            && intersects_view(transform, node.size(), target.physical_size(), clip);
        if redraw.visible != visible {
            redraw.visible = visible;
        }
        let active = visible && redraw.pending();
        if camera.is_active != active {
            camera.is_active = active;
        }
        if active
            && submitted.is_none_or(|frame| {
                frame.revision != redraw.frame.revision
                    || !Arc::ptr_eq(&frame.rendered, &redraw.frame.rendered)
            })
        {
            commands.entity(entity).insert(redraw.frame.clone());
        }
    }
}

fn intersects_view(
    transform: &UiGlobalTransform,
    size: Vec2,
    target: UVec2,
    clip: Option<&CalculatedClip>,
) -> bool {
    let local = Rect::from_center_size(Vec2::ZERO, size);
    let world = transform_bounds(local, **transform);
    let on_screen = world.intersect(Rect::from_corners(Vec2::ZERO, target.as_vec2()));
    if on_screen.is_empty() {
        return false;
    }
    clip.is_none_or(|clip| {
        clip.rects().is_some_and(|rects| {
            rects.iter().all(|rect| {
                let bounds = transform_bounds(on_screen, rect.world_to_clip_local);
                !bounds.intersect(rect.rect).is_empty()
            })
        })
    })
}

fn transform_bounds(bounds: Rect, transform: Affine2) -> Rect {
    // Test the enclosing rectangle so a rotated clip can only keep extra draws.
    Rect::from_center_half_size(
        transform.transform_point2(bounds.center()),
        transform.matrix2.abs() * bounds.half_size(),
    )
}

fn finish_frames(
    wake: Option<Res<PipelineWake>>,
    pipelines: Res<PipelineCache>,
    frames: Query<(&CanvasFrame, Has<ViewTarget>), With<ExtractedCamera>>,
) {
    let ready = pipelines.waiting_pipelines().next().is_none();
    let mut retry = false;
    for (frame, has_target) in &frames {
        if ready && has_target {
            // Acknowledge the revision extracted for this frame, even if the UI has changed since.
            frame.rendered.store(frame.revision, Ordering::Release);
        } else {
            retry = true;
        }
    }
    if retry && let Some(wake) = wake {
        (wake.0)();
    }
}
