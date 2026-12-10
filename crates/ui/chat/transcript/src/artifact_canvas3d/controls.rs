use super::{ResetView, SpatialCanvas, view_projection, view_transform};
use crate::{artifact_canvas::CanvasRedraw, artifact_state};
use agentelier_bridge_connection::Canvas3dView;
use agentelier_ui_agent_host::MountedReplyArtifact;
use agentelier_ui_theme::secondary_button;
use bevy::{
    input::mouse::MouseScrollUnit,
    picking::{
        events::{PointerDrag, PointerScroll},
        pointer::PointerButton,
    },
    prelude::*,
    ui_widgets::Activate,
};
use bevy_widgetry::text::WidgetryText;

enum Gesture {
    Orbit(Vec2),
    Pan(Vec2),
    Zoom(f32),
    Reset,
}

pub(super) fn reset_button() -> impl Scene {
    bsn! {
        Name("ChatReplyCanvas3dReset")
        @secondary_button(bsn_list! { Text("重置视角") WidgetryText })
        Node { align_self: AlignSelf::End }
        on(reset)
    }
}

pub(super) fn drag(
    mut event: On<PointerDrag>,
    keys: Res<ButtonInput<KeyCode>>,
    nodes: Query<&ComputedNode>,
    mut commands: Commands,
) {
    let viewport = event.entity;
    if event.button != PointerButton::Primary || !event.delta.is_finite() {
        return;
    }
    let Ok(node) = nodes.get(viewport) else {
        return;
    };
    let height = node.size().y * node.inverse_scale_factor();
    if height <= 0.0 {
        return;
    }
    event.propagate(false);
    let gesture = if keys.pressed(KeyCode::Space) {
        Gesture::Pan(event.delta / height)
    } else {
        Gesture::Orbit(event.delta)
    };
    commands.queue(move |world: &mut World| change(world, viewport, gesture));
}

pub(super) fn scroll(mut event: On<PointerScroll>, mut commands: Commands) {
    if !event.y.is_finite() || event.y == 0.0 {
        return;
    }
    let sensitivity = match event.unit {
        MouseScrollUnit::Line => 0.14,
        MouseScrollUnit::Pixel => 0.0035,
    };
    let viewport = event.entity;
    let exponent = (-event.y * sensitivity).clamp(-10.0, 10.0);
    event.propagate(false);
    commands.queue(move |world: &mut World| change(world, viewport, Gesture::Zoom(exponent)));
}

fn reset(event: On<Activate>, buttons: Query<&ResetView>, mut commands: Commands) {
    if let Ok(button) = buttons.get(event.entity) {
        let viewport = button.viewport;
        commands.queue(move |world: &mut World| change(world, viewport, Gesture::Reset));
    }
}

fn change(world: &mut World, viewport: Entity, gesture: Gesture) {
    let Some(canvas) = world.get::<SpatialCanvas>(viewport) else {
        return;
    };
    let owner = canvas.owner;
    if !artifact_state::is_active(world, owner) {
        return;
    }
    let Some(scene) = canvas.scene.as_ref() else {
        return;
    };
    let camera = scene.camera;
    let before = canvas.view;
    let view = view_for_gesture(before, canvas.initial_view, gesture);
    if view == before || view.validate().is_err() {
        return;
    }
    let id = canvas.id.clone();
    world
        .entity_mut(camera)
        .insert((view_transform(view), view_projection(view)));
    CanvasRedraw::mark(world, viewport);
    world
        .get_mut::<SpatialCanvas>(viewport)
        .unwrap_or_else(|| panic!("Missing spatial canvas at {viewport}"))
        .view = view;
    let mut state = world
        .get::<MountedReplyArtifact>(owner)
        .unwrap_or_else(|| panic!("Missing spatial canvas owner at {owner}"))
        .effective
        .clone();
    state.camera_views.insert(id, view);
    artifact_state::accept(world, owner, state);
}

fn view_for_gesture(
    mut view: Canvas3dView,
    initial: Canvas3dView,
    gesture: Gesture,
) -> Canvas3dView {
    match gesture {
        Gesture::Orbit(delta) => {
            if delta.x.abs() > 0.001 {
                view.yaw_degrees = (view.yaw_degrees - delta.x * 0.35).rem_euclid(360.0);
            }
            if delta.y.abs() > 0.001 {
                view.pitch_degrees = (view.pitch_degrees + delta.y * 0.35).clamp(-89.99, 89.99);
            }
        }
        Gesture::Pan(fraction) => {
            let orientation = view_transform(view).rotation;
            let half_fov = PerspectiveProjection::default().fov * 0.5;
            let height = (view.distance * half_fov.tan()) * 2.0;
            let offset = orientation * Vec3::new(-fraction.x, fraction.y, 0.0) * height;
            view.target = (Vec3::from_array(view.target) + offset).to_array();
        }
        Gesture::Zoom(exponent) => {
            let near = (initial.distance * 0.02).max(f32::MIN_POSITIVE);
            let far = (initial.distance * 50.0)
                .min(f32::MAX.sqrt() * 0.5)
                .max(initial.distance)
                .max(near);
            view.distance = (view.distance * exponent.exp()).clamp(near, far);
        }
        Gesture::Reset => return initial,
    }
    view
}
