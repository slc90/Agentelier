use bevy::{
    math::Affine2,
    prelude::*,
    ui::{CalculatedClip, UiGlobalTransform},
};

pub(super) fn intersects_view(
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
