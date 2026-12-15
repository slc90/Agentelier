use agentelier_bridge_connection::ProjectedSpatialGeometry;
use bevy::{
    asset::RenderAssetUsages,
    camera::visibility::RenderLayers,
    mesh::{Indices, MeshVertexBufferLayoutRef, PrimitiveTopology},
    pbr::{MaterialPipeline, MaterialPipelineKey},
    prelude::*,
    render::render_resource::{
        AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError,
    },
    shader::ShaderRef,
};
use std::collections::{HashMap, HashSet};

pub(super) fn install(app: &mut App) {
    app.add_plugins(MaterialPlugin::<CanvasMaterial>::default());
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
#[bind_group_data(bool)]
pub(super) struct CanvasMaterial {
    #[uniform(0)]
    color: LinearRgba,
    double_sided: bool,
}

impl From<&CanvasMaterial> for bool {
    fn from(material: &CanvasMaterial) -> Self {
        material.double_sided
    }
}

impl Material for CanvasMaterial {
    fn fragment_shader() -> ShaderRef {
        agentelier_ui_assets::canvas3d_shader().into()
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        let double_sided = key.bind_group_data;
        if double_sided {
            descriptor.primitive.cull_mode = None;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct MaterialKey {
    color: agentelier_bridge_connection::ArtifactColor,
    surface: bool,
}

pub(super) struct GeometryLayer {
    root: Entity,
    layer: usize,
    materials: HashMap<MaterialKey, Handle<CanvasMaterial>>,
}

pub(super) struct RenderedGeometry {
    root: Entity,
    parts: Vec<Entity>,
    material: Option<MaterialKey>,
}

impl RenderedGeometry {
    pub(super) fn root(&self) -> Entity {
        self.root
    }
}

impl MaterialKey {
    fn shaded(self) -> bool {
        self.surface
            && !matches!(
                self.color,
                agentelier_bridge_connection::ArtifactColor::Exact(_)
            )
    }
}

impl GeometryLayer {
    pub(super) fn new(world: &mut World, scene: Entity, layer: usize) -> Self {
        let root = world
            .spawn((
                Name::new("ChatReplyCanvas3dGeometry"),
                Transform::default(),
                Visibility::default(),
                ChildOf(scene),
            ))
            .id();
        Self {
            root,
            layer,
            materials: HashMap::new(),
        }
    }

    pub(super) fn root(&self) -> Entity {
        self.root
    }

    #[cfg(feature = "brp")]
    pub(super) fn material_count(&self) -> usize {
        self.materials.len()
    }

    pub(super) fn create(&self, world: &mut World, id: &str) -> RenderedGeometry {
        let root = world
            .spawn((
                Name::new(id.to_owned()),
                Transform::default(),
                Visibility::default(),
                ChildOf(self.root),
            ))
            .id();
        RenderedGeometry {
            root,
            parts: Vec::new(),
            material: None,
        }
    }

    pub(super) fn update(
        &mut self,
        world: &mut World,
        rendered: &mut RenderedGeometry,
        color: agentelier_bridge_connection::ArtifactColor,
        geometry: ProjectedSpatialGeometry,
        geometry_changed: bool,
    ) {
        let key = MaterialKey {
            color,
            surface: matches!(geometry, ProjectedSpatialGeometry::Mesh { .. }),
        };
        let material = self
            .materials
            .entry(key)
            .or_insert_with(|| {
                world
                    .resource_mut::<Assets<CanvasMaterial>>()
                    .add(CanvasMaterial {
                        color: crate::mount::artifact_color(key.color).to_linear(),
                        double_sided: key.surface,
                    })
            })
            .clone();
        let shading_changed = rendered
            .material
            .is_some_and(|old| old.shaded() != key.shaded());
        if rendered.material != Some(key) {
            for &entity in &rendered.parts {
                world
                    .entity_mut(entity)
                    .insert(MeshMaterial3d(material.clone()));
            }
            rendered.material = Some(key);
        }
        if geometry_changed || shading_changed {
            update_geometry(world, rendered, self.layer, &material, geometry);
        }
    }

    pub(super) fn retain_materials<'a>(
        &mut self,
        shapes: impl Iterator<Item = &'a RenderedGeometry>,
    ) {
        let used: HashSet<_> = shapes.filter_map(|shape| shape.material).collect();
        self.materials.retain(|key, _| used.contains(key));
    }
}

#[derive(Clone, Resource)]
struct SpatialMeshes {
    point: Handle<Mesh>,
    shaft: Handle<Mesh>,
    tip: Handle<Mesh>,
}

impl FromWorld for SpatialMeshes {
    fn from_world(world: &mut World) -> Self {
        let mut assets = world.resource_mut::<Assets<Mesh>>();
        Self {
            point: assets.add(Sphere::new(1.0)),
            shaft: assets.add(Cylinder::new(1.0, 1.0)),
            tip: assets.add(Cone::new(1.0, 1.0)),
        }
    }
}

fn update_geometry(
    world: &mut World,
    rendered: &mut RenderedGeometry,
    layer: usize,
    material: &Handle<CanvasMaterial>,
    geometry: ProjectedSpatialGeometry,
) {
    let meshes = world.get_resource_or_init::<SpatialMeshes>().clone();
    let mut update = |world: &mut World, index, mesh, transform| {
        update_part(world, rendered, layer, material, index, mesh, transform)
    };
    let parts = match geometry {
        ProjectedSpatialGeometry::Point { at, radius } => {
            update(
                world,
                0,
                &meshes.point,
                Transform::from_translation(Vec3::from_array(at)).with_scale(Vec3::splat(radius)),
            );
            1
        }
        ProjectedSpatialGeometry::Path { points, radius } => {
            for (index, pair) in points.windows(2).enumerate() {
                let from = Vec3::from_array(pair[0]);
                let delta = Vec3::from_array(pair[1]) - from;
                let length = delta.length();
                update(
                    world,
                    index,
                    &meshes.shaft,
                    segment(from, delta / length, length, radius),
                );
            }
            points.len() - 1
        }
        ProjectedSpatialGeometry::Arrow {
            from,
            to,
            radius,
            head_length,
            head_radius,
        } => {
            let from = Vec3::from_array(from);
            let to = Vec3::from_array(to);
            let delta = to - from;
            let length = delta.length();
            let direction = delta / length;
            update(
                world,
                0,
                &meshes.shaft,
                segment(from, direction, length - head_length, radius),
            );
            update(
                world,
                1,
                &meshes.tip,
                segment(
                    to - direction * head_length,
                    direction,
                    head_length,
                    head_radius,
                ),
            );
            2
        }
        ProjectedSpatialGeometry::Mesh { vertices, indices } => {
            let mut mesh = Mesh::new(
                PrimitiveTopology::TriangleList,
                RenderAssetUsages::RENDER_WORLD,
            )
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vertices)
            .with_inserted_indices(Indices::U32(indices));
            if rendered.material.is_some_and(MaterialKey::shaded) {
                // Two-sided surfaces use the same soft wash regardless of winding.
                mesh.duplicate_vertices();
                mesh.compute_flat_normals();
                let direction = Vec3::new(-0.45, 0.8, 0.35).normalize();
                let ambient = 0.64;
                let colors = mesh
                    .attribute(Mesh::ATTRIBUTE_NORMAL)
                    .and_then(|attribute| attribute.as_float3())
                    .unwrap_or_else(|| panic!("Flat spatial mesh normals must be Float32x3"))
                    .iter()
                    .map(|normal| {
                        let light = Vec3::from_array(*normal).dot(direction).abs();
                        let shade = ambient + (1.0 - ambient) * light;
                        [shade, shade, shade, 1.0]
                    })
                    .collect::<Vec<_>>();
                mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
            }
            let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
            update_part(
                world,
                rendered,
                layer,
                material,
                0,
                &mesh,
                Transform::default(),
            );
            1
        }
        ProjectedSpatialGeometry::Label { .. } => unreachable!("Labels belong to the UI overlay"),
    };
    for entity in rendered.parts.drain(parts..) {
        world.despawn(entity);
    }
}

fn update_part(
    world: &mut World,
    rendered: &mut RenderedGeometry,
    layer: usize,
    material: &Handle<CanvasMaterial>,
    index: usize,
    mesh: &Handle<Mesh>,
    transform: Transform,
) {
    if let Some(&entity) = rendered.parts.get(index) {
        let mut part = world.entity_mut(entity);
        if part
            .get::<Mesh3d>()
            .is_none_or(|current| current.0 != *mesh)
        {
            part.insert(Mesh3d(mesh.clone()));
        }
        part.get_mut::<Transform>()
            .unwrap_or_else(|| panic!("Missing transform on spatial part {entity}"))
            .set_if_neq(transform);
    } else {
        let entity = world
            .spawn((
                Mesh3d(mesh.clone()),
                MeshMaterial3d(material.clone()),
                transform,
                RenderLayers::none().with(layer),
                ChildOf(rendered.root),
            ))
            .id();
        rendered.parts.push(entity);
    }
}

fn segment(from: Vec3, direction: Vec3, length: f32, radius: f32) -> Transform {
    Transform::from_translation(from + direction * (length * 0.5))
        .with_rotation(Quat::from_rotation_arc(Vec3::Y, direction))
        .with_scale(Vec3::new(radius, length, radius))
}
