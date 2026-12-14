//! Widgetry ignores slider input without native focus. BRP can send discrete
//! positions to its public value API without ever activating the host window.

use bevy::{
    camera::NormalizedRenderTarget,
    ecs::system::SystemParam,
    input::{ButtonState, keyboard::KeyboardInput},
    input_focus::{FocusedInput, InputFocus},
    picking::{
        events::{Pointer, PointerClick, PointerDrag},
        pointer::{PointerButton, PointerId},
    },
    prelude::*,
    ui::{InteractionDisabled, UiGlobalTransform},
};
use bevy_widgetry::slider::{
    WidgetrySliderHeadless, WidgetrySliderLinear, WidgetrySliderOrientation, WidgetrySliderState,
};

pub(super) fn install(app: &mut App) {
    app.add_observer(click).add_observer(drag).add_observer(key);
}

#[derive(SystemParam)]
struct Sliders<'w, 's> {
    windows: Query<'w, 's, &'static Window>,
    controls: Query<
        'w,
        's,
        (
            &'static WidgetrySliderState,
            &'static WidgetrySliderLinear,
            &'static InheritedVisibility,
        ),
    >,
    parents: Query<'w, 's, &'static ChildOf>,
    disabled: Query<'w, 's, (), With<InteractionDisabled>>,
    layout: Query<'w, 's, (&'static ComputedNode, &'static UiGlobalTransform)>,
    commands: Commands<'w, 's>,
}

impl Sliders<'_, '_> {
    fn active(
        &self,
        entity: Entity,
        window: Entity,
    ) -> Option<(WidgetrySliderState, WidgetrySliderLinear, f32)> {
        let (state, linear, visibility) = self.controls.get(entity).ok()?;
        let window = self.windows.get(window).ok()?;
        if window.focused
            || !window.visible
            || !visibility.get()
            || std::iter::once(entity)
                .chain(self.parents.iter_ancestors(entity))
                .any(|node| self.disabled.contains(node))
        {
            return None;
        }
        Some((*state, *linear, window.scale_factor()))
    }

    fn seek(&mut self, entity: Entity, pointer: &Pointer, button: PointerButton) {
        let NormalizedRenderTarget::Window(window) = pointer.target else {
            return;
        };
        if button != PointerButton::Primary || !matches!(pointer.id, PointerId::Custom(_)) {
            return;
        }
        let Some((state, linear, scale)) = self.active(entity, window.entity()) else {
            return;
        };
        let Ok((rail, transform)) = self.layout.get(linear.track) else {
            return;
        };
        let Ok((thumb, _)) = self.layout.get(linear.thumb) else {
            return;
        };
        let Some(inverse) = transform.try_inverse() else {
            return;
        };
        let local = inverse.transform_point2(pointer.position * scale);
        let extent = rail.size() - thumb.size();
        let (offset, span) = match linear.orientation {
            WidgetrySliderOrientation::Horizontal => (local.x, extent.x),
            WidgetrySliderOrientation::Vertical => (-local.y, extent.y),
        };
        if span <= 0.0 || !offset.is_finite() {
            return;
        }
        let fraction = f64::from(offset / span + 0.5).clamp(0.0, 1.0);
        let min = f64::from(state.min());
        let max = f64::from(state.max());
        let delta = fraction * (max - min);
        let value = match state.step().map(f64::from) {
            Some(step) if fraction < 1.0 => min + (delta / step).round() * step,
            _ => min + delta,
        };
        WidgetrySliderHeadless::set_value(&mut self.commands, entity, value.clamp(min, max) as f32);
    }
}

fn click(event: On<PointerClick>, mut sliders: Sliders) {
    sliders.seek(event.entity, &event.pointer, event.button);
}

fn drag(event: On<PointerDrag>, mut sliders: Sliders) {
    sliders.seek(event.entity, &event.pointer, event.button);
}

fn key(mut event: On<FocusedInput<KeyboardInput>>, focus: Res<InputFocus>, mut sliders: Sliders) {
    let entity = event.focused_entity;
    if event.input.state != ButtonState::Pressed || focus.get() != Some(entity) {
        return;
    }
    let Some((state, linear, _)) = sliders.active(entity, event.input.window) else {
        return;
    };
    let Some(step) = state.step() else { return };
    use WidgetrySliderOrientation::{Horizontal, Vertical};
    let increase = match (linear.orientation, event.input.key_code) {
        (Horizontal, KeyCode::ArrowRight) | (Vertical, KeyCode::ArrowUp) => true,
        (Horizontal, KeyCode::ArrowLeft) | (Vertical, KeyCode::ArrowDown) => false,
        _ => return,
    };
    event.propagate(false);
    let value = state.value() + if increase { step } else { -step };
    WidgetrySliderHeadless::set_value(
        &mut sliders.commands,
        entity,
        value.clamp(state.min(), state.max()),
    );
}
