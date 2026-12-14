use bevy::{
    camera::CameraUpdateSystems, prelude::*, text::FontSource, transform::TransformSystems,
    window::RequestRedraw,
};
use bevy_widgetry_core::offscreen::OffscreenUpdate;

#[derive(Clone, Component)]
pub(super) struct SpatialLabel {
    camera: Entity,
    anchor: Vec3,
    projected: Option<Vec2>,
}

pub(super) fn install(app: &mut App) {
    app.add_systems(
        PostUpdate,
        project_labels
            .after(CameraUpdateSystems)
            .after(TransformSystems::Propagate)
            .after(OffscreenUpdate),
    );
}

pub(super) fn scene(
    camera: Entity,
    id: String,
    at: [f32; 3],
    content: String,
    role: agentelier_bridge_connection::ArtifactColor,
    size: f32,
    font: &Handle<Font>,
) -> impl Scene + use<> {
    let label = SpatialLabel {
        camera,
        anchor: Vec3::from_array(at),
        projected: None,
    };
    let font = TextFont {
        font: FontSource::Handle(font.clone()),
        font_size: size.into(),
        ..default()
    };
    let ink = crate::artifact_reply::artifact_color(role);
    bsn! {
        Name(id)
        Pickable::IGNORE
        template(move |_| Ok(label.clone()))
        Node { position_type: PositionType::Absolute, padding: UiRect::left(px(5)) }
        Visibility::Hidden
        Text(content) TextColor(ink) TextLayout::no_wrap()
        template(move |_| Ok(font.clone()))
    }
}

pub(super) fn update(
    world: &mut World,
    entity: Entity,
    at: [f32; 3],
    content: String,
    role: agentelier_bridge_connection::ArtifactColor,
    size: f32,
) {
    let mut label = world.entity_mut(entity);
    let ink = crate::artifact_reply::artifact_color(role);
    label
        .get_mut::<SpatialLabel>()
        .unwrap_or_else(|| panic!("Missing spatial label at {entity}"))
        .anchor = Vec3::from_array(at);
    label
        .get_mut::<Text>()
        .unwrap_or_else(|| panic!("Missing spatial label text at {entity}"))
        .set_if_neq(Text(content));
    label
        .get_mut::<TextColor>()
        .unwrap_or_else(|| panic!("Missing spatial label ink at {entity}"))
        .set_if_neq(TextColor(ink));
    label
        .get_mut::<TextFont>()
        .unwrap_or_else(|| panic!("Missing spatial label font at {entity}"))
        .map_unchanged(|font| &mut font.font_size)
        .set_if_neq(size.into());
}

fn project_labels(
    mut labels: Query<(&mut SpatialLabel, &mut Node, &mut Visibility)>,
    cameras: Query<(&Camera, &GlobalTransform)>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    let mut changed = false;
    for (mut label, mut node, mut visibility) in &mut labels {
        let projected = cameras
            .get(label.camera)
            .ok()
            .and_then(|(camera, transform)| {
                let bounds = camera.logical_viewport_rect()?;
                let point = camera.world_to_viewport(transform, label.anchor).ok()?;
                bounds
                    .contains(point)
                    .then(|| (point - bounds.min) / bounds.size())
            });
        if label.projected == projected {
            continue;
        }
        label.projected = projected;
        if let Some(point) = projected {
            node.left = percent(point.x * 100.0);
            node.top = percent(point.y * 100.0);
            *visibility = Visibility::Inherited;
        } else {
            *visibility = Visibility::Hidden;
        }
        changed = true;
    }
    if changed {
        redraw.write(RequestRedraw);
    }
}

#[cfg(feature = "brp")]
#[derive(serde::Serialize, schemars::JsonSchema)]
pub(super) struct LabelProjection {
    id: String,
    entity: u64,
    normalized_position: Option<[f32; 2]>,
}

#[cfg(feature = "brp")]
pub(super) fn projections(
    camera: Entity,
    labels: &Query<(Entity, &Name, &SpatialLabel)>,
) -> Vec<LabelProjection> {
    labels
        .iter()
        .filter(|(_, _, label)| label.camera == camera)
        .map(|(entity, name, label)| LabelProjection {
            id: name.as_str().to_owned(),
            entity: entity.to_bits(),
            normalized_position: label.projected.map(|point| point.to_array()),
        })
        .collect()
}
