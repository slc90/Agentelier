mod controls;
mod labels;

use crate::{artifact_action, artifacts::address_scene};
use agentelier_bridge_connection::{
    Canvas3dDrawing, Canvas3dView, ProjectedSpatialGeometry, ProjectedSpatialItem,
};
use agentelier_ui_agent_host::{InteractiveArtifactRoot, MountedReplyArtifact};
use agentelier_ui_theme::REPLY_ARTIFACT_GAP;
use bevy::{
    asset::RenderAssetUsages,
    camera::visibility::{RenderLayers, VisibilitySystems},
    core_pipeline::tonemapping::{DebandDither, Tonemapping},
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
    render::{
        Render, RenderApp, RenderSystems,
        camera::ExtractedCamera,
        extract_component::{ExtractComponent, ExtractComponentPlugin},
        render_resource::PipelineCache,
    },
    window::RequestRedraw,
    winit::{EventLoopProxyWrapper, WinitUserEvent},
};
use bevy_widgetry_core::{
    offscreen::{OffscreenTarget, OffscreenUpdate, OffscreenViewport},
    scene::apply_scene,
};

#[derive(Component)]
struct SpatialCanvas {
    owner: Entity,
    id: String,
    initial_view: Canvas3dView,
    view: Canvas3dView,
    font: Handle<Font>,
    scene: Option<SpatialScene>,
    visible: Option<SpatialContents>,
}

#[derive(Clone, Component, FromTemplate)]
struct ResetView {
    viewport: Entity,
}

struct SpatialScene {
    scene: Entity,
    camera: Entity,
    layer: usize,
    size: Option<UVec2>,
}

struct SpatialContents {
    root: Entity,
    labels: Option<Entity>,
    drawing: Canvas3dDrawing,
}

impl SpatialContents {
    fn discard(self, world: &mut World) {
        world.despawn(self.root);
        if let Some(labels) = self.labels {
            world.despawn(labels);
        }
    }
}

#[derive(Component, Clone, ExtractComponent)]
#[extract_app(RenderApp)]
struct SpatialCamera;

#[derive(Resource)]
struct PipelineWake(Box<dyn Fn() + Send + Sync>);

pub(super) struct StagedSpatial {
    viewport: Entity,
    contents: SpatialContents,
}

impl StagedSpatial {
    pub(super) fn discard(self, world: &mut World) {
        self.contents.discard(world);
    }

    pub(super) fn show(self, world: &mut World) {
        world
            .entity_mut(self.contents.root)
            .insert(Visibility::Inherited);
        if let Some(labels) = self.contents.labels {
            world.entity_mut(labels).insert(Visibility::Inherited);
        }
        let previous = world
            .get_mut::<SpatialCanvas>(self.viewport)
            .unwrap_or_else(|| panic!("Missing spatial canvas at {}", self.viewport))
            .visible
            .replace(self.contents);
        if let Some(previous) = previous {
            previous.discard(world);
        }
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

pub(super) fn install(app: &mut App) {
    labels::install(app);
    app.add_plugins(ExtractComponentPlugin::<SpatialCamera>::default())
        .add_systems(
            PostUpdate,
            update_viewports
                .in_set(OffscreenUpdate)
                .before(VisibilitySystems::UpdateFrusta),
        );
    let proxy = app
        .world()
        .get_resource::<EventLoopProxyWrapper>()
        .map(|proxy| (**proxy).clone());
    if let Some(proxy) = proxy
        && let Some(render) = app.get_sub_app_mut(RenderApp)
    {
        render.insert_resource(PipelineWake(Box::new(move || {
            let _delivery = proxy.send_event(WinitUserEvent::WakeUp);
        })));
        render.add_systems(
            Render,
            wake_while_pipelines_compile.in_set(RenderSystems::Cleanup),
        );
    }
    #[cfg(feature = "brp")]
    agentelier_ui_runtime::brp::register_method(
        app,
        "chat_reply_canvases_3d",
        "Read the private scene, camera, render layer, texture, observing view and current geometry of each mounted spatial reply canvas.",
        spatial_states,
    );
}

fn wake_while_pipelines_compile(
    wake: Res<PipelineWake>,
    pipelines: Res<PipelineCache>,
    cameras: Query<(), (With<SpatialCamera>, With<ExtractedCamera>)>,
) {
    if !cameras.is_empty() && pipelines.waiting_pipelines().next().is_some() {
        (wake.0)();
    }
}

pub(super) fn scene(
    owner: Entity,
    id: String,
    view: Canvas3dView,
    font: Handle<Font>,
    address: &str,
) -> impl Scene + use<> {
    let aspect = Some(2.0);
    let viewport = bsn! {
        Name("ChatReplyCanvas3d")
        Pickable::default()
        Node {
            width: percent(100), min_width: px(0), max_width: percent(100),
            aspect_ratio: aspect, flex_shrink: 0.0, overflow: Overflow::clip()
        }
        @address_scene(address.to_owned())
        template(move |_| Ok(SpatialCanvas {
            owner, id: id.clone(), initial_view: view, view, font: font.clone(),
            scene: None, visible: None
        }))
        on(controls::drag)
        on(controls::scroll)
    };
    bsn! {
        Name("ChatReplySpatialPreview")
        Node { width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column,
            row_gap: px(REPLY_ARTIFACT_GAP) }
        Children [
            #Viewport @viewport--
            @controls::reset_button()
            ResetView { viewport: #Viewport }
        ]
    }
}

pub(super) fn prepare(
    world: &mut World,
    owner: Entity,
    id: &str,
    drawing: Canvas3dDrawing,
) -> Result<Option<StagedSpatial>, String> {
    let (viewport, canvas) = world
        .query::<(Entity, &SpatialCanvas)>()
        .iter(world)
        .find(|(_, canvas)| canvas.owner == owner && canvas.id == id)
        .ok_or_else(|| format!("找不到三维回复画布 {id:?}"))?;
    if canvas
        .visible
        .as_ref()
        .is_some_and(|visible| visible.drawing == drawing)
    {
        return Ok(None);
    }
    let projected = drawing.project()?;
    let view = world
        .get::<MountedReplyArtifact>(owner)
        .and_then(|mount| mount.effective.camera_views.get(id))
        .copied()
        .unwrap_or(canvas.initial_view);
    let font = canvas.font.clone();
    let (scene, camera, layer) = match &canvas.scene {
        Some(scene) => (scene.scene, scene.camera, scene.layer),
        None => bind_scene(world, viewport, view)?,
    };
    let shared = world.get_resource_or_init::<SpatialMeshes>().clone();
    let root = world
        .spawn((
            Name::new("ChatReplyCanvas3dGeometry"),
            Transform::default(),
            Visibility::Hidden,
            ChildOf(scene),
        ))
        .id();
    let label_scenes: Vec<_> = projected
        .into_iter()
        .filter_map(|item| match item.geometry {
            ProjectedSpatialGeometry::Label { at, content, size } => Some(labels::scene(
                camera, item.id, at, content, item.color, size, &font,
            )),
            _ => {
                spawn_item(world, root, layer, &shared, item);
                None
            }
        })
        .collect();
    let labels = if label_scenes.is_empty() {
        None
    } else {
        let mut overlay = world.spawn_empty();
        let layer = overlay.id();
        if let Err(error) = apply_scene(
            &mut overlay,
            bsn! {
                Name("ChatReplyCanvas3dLabels")
                Pickable::IGNORE
                ChildOf(viewport)
                Node { position_type: PositionType::Absolute,
                    left: px(0), right: px(0), top: px(0), bottom: px(0) }
                Visibility::Hidden
                Children [{label_scenes}]
            },
        ) {
            world.despawn(root);
            world.despawn(layer);
            return Err(format!("无法构建三维画布标签：{error}"));
        }
        Some(layer)
    };
    Ok(Some(StagedSpatial {
        viewport,
        contents: SpatialContents {
            root,
            labels,
            drawing,
        },
    }))
}

fn bind_scene(
    world: &mut World,
    viewport: Entity,
    view: Canvas3dView,
) -> Result<(Entity, Entity, usize), String> {
    let target = OffscreenTarget::allocate(world, viewport)
        .map_err(|error| format!("无法分配三维视口：{error}"))?;
    let layer = target.layer();
    let scene = world
        .spawn((
            Name::new("ChatReplyCanvas3dScene"),
            InteractiveArtifactRoot,
            Transform::default(),
            Visibility::default(),
        ))
        .id();
    let camera = world
        .spawn((
            Name::new("ChatReplyCanvas3dCamera"),
            SpatialCamera,
            Camera3d::default(),
            Camera {
                order: -1,
                is_active: false,
                clear_color: ClearColorConfig::Custom(Color::NONE),
                ..default()
            },
            view_projection(view),
            Tonemapping::None,
            DebandDither::Disabled,
            view_transform(view),
            RenderLayers::none().with(layer),
            ChildOf(scene),
        ))
        .id();
    let lease = target
        .bind(world, viewport, camera, scene)
        .map_err(|error| format!("无法关联三维视口：{error}"))?;
    world.entity_mut(viewport).insert(lease);
    let mut canvas = world
        .get_mut::<SpatialCanvas>(viewport)
        .unwrap_or_else(|| panic!("Missing spatial canvas at {viewport}"));
    canvas.view = view;
    canvas.scene = Some(SpatialScene {
        scene,
        camera,
        layer,
        size: None,
    });
    Ok((scene, camera, layer))
}

fn view_transform(view: Canvas3dView) -> Transform {
    let (yaw_sin, yaw_cos) = view.yaw_degrees.rem_euclid(360.0).to_radians().sin_cos();
    let (pitch_sin, pitch_cos) = view.pitch_degrees.to_radians().sin_cos();
    let direction = Vec3::new(yaw_sin * pitch_cos, pitch_sin, yaw_cos * pitch_cos);
    let position = Vec3::from_array(view.target) + view.distance * direction;
    Transform::from_translation(position).looking_to(-direction, Vec3::Y)
}

fn view_projection(view: Canvas3dView) -> Projection {
    Projection::Perspective(PerspectiveProjection {
        near: (view.distance * 0.001).max(f32::MIN_POSITIVE),
        far: (view.distance * 100.0).max(1000.0),
        ..default()
    })
}

fn spawn_item(
    world: &mut World,
    parent: Entity,
    layer: usize,
    meshes: &SpatialMeshes,
    item: ProjectedSpatialItem,
) {
    let item_root = world
        .spawn((
            Name::new(item.id),
            Transform::default(),
            Visibility::default(),
            ChildOf(parent),
        ))
        .id();
    let [r, g, b] = item.color;
    let surface = matches!(item.geometry, ProjectedSpatialGeometry::Mesh { .. });
    let material = world
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial {
            base_color: Color::srgb_u8(r, g, b),
            unlit: true,
            cull_mode: if surface {
                None
            } else {
                StandardMaterial::default().cull_mode
            },
            ..default()
        });
    let part = |world: &mut World, mesh: &Handle<Mesh>, transform: Transform| {
        world.spawn((
            Mesh3d(mesh.clone()),
            MeshMaterial3d(material.clone()),
            transform,
            RenderLayers::none().with(layer),
            ChildOf(item_root),
        ));
    };
    match item.geometry {
        ProjectedSpatialGeometry::Point { at, radius } => part(
            world,
            &meshes.point,
            Transform::from_translation(Vec3::from_array(at)).with_scale(Vec3::splat(radius)),
        ),
        ProjectedSpatialGeometry::Path { points, radius } => {
            for pair in points.windows(2) {
                let from = Vec3::from_array(pair[0]);
                let to = Vec3::from_array(pair[1]);
                let delta = to - from;
                let length = delta.length();
                part(
                    world,
                    &meshes.shaft,
                    segment(from, delta / length, length, radius),
                );
            }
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
            let shaft_length = length - head_length;
            part(
                world,
                &meshes.shaft,
                segment(from, direction, shaft_length, radius),
            );
            part(
                world,
                &meshes.tip,
                segment(
                    to - direction * head_length,
                    direction,
                    head_length,
                    head_radius,
                ),
            );
        }
        ProjectedSpatialGeometry::Mesh { vertices, indices } => {
            let surface = Mesh::new(
                PrimitiveTopology::TriangleList,
                RenderAssetUsages::RENDER_WORLD,
            )
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vertices)
            .with_inserted_indices(Indices::U32(indices));
            let mesh = world.resource_mut::<Assets<Mesh>>().add(surface);
            part(world, &mesh, Transform::default());
        }
        ProjectedSpatialGeometry::Label { .. } => unreachable!("Labels belong to the UI overlay"),
    }
}

fn segment(from: Vec3, direction: Vec3, length: f32, radius: f32) -> Transform {
    Transform::from_translation(from + direction * (length * 0.5))
        .with_rotation(Quat::from_rotation_arc(Vec3::Y, direction))
        .with_scale(Vec3::new(radius, length, radius))
}

fn update_viewports(world: &mut World) {
    let viewports: Vec<_> = world
        .query_filtered::<Entity, (With<SpatialCanvas>, With<OffscreenViewport>)>()
        .iter(world)
        .collect();
    for viewport in viewports {
        match OffscreenViewport::update(world, viewport) {
            Ok(size) => {
                let mut canvas = world
                    .get_mut::<SpatialCanvas>(viewport)
                    .unwrap_or_else(|| panic!("Missing spatial canvas at {viewport}"));
                let scene = canvas
                    .scene
                    .as_mut()
                    .unwrap_or_else(|| panic!("Missing spatial scene at {viewport}"));
                if scene.size != size {
                    scene.size = size;
                    world.write_message(RequestRedraw);
                }
            }
            Err(error) => {
                let owner = world
                    .get::<SpatialCanvas>(viewport)
                    .unwrap_or_else(|| panic!("Missing spatial canvas at {viewport}"))
                    .owner;
                artifact_action::set_error(
                    world,
                    owner,
                    Some(format!("无法更新三维视口：{error}")),
                );
            }
        }
    }
}

#[cfg(feature = "brp")]
#[derive(serde::Serialize, schemars::JsonSchema)]
struct SpatialState {
    entity: u64,
    owner: u64,
    id: String,
    camera: u64,
    scene: u64,
    geometry: u64,
    layer: usize,
    texture: String,
    physical_size: Option<[u32; 2]>,
    view: Canvas3dView,
    drawing: Canvas3dDrawing,
    labels: Vec<labels::LabelProjection>,
}

#[cfg(feature = "brp")]
fn spatial_states(
    In(params): agentelier_ui_runtime::brp::Request,
    views: Query<(Entity, &SpatialCanvas)>,
    targets: Query<&bevy::camera::RenderTarget>,
    labels: Query<(Entity, &Name, &labels::SpatialLabel)>,
) -> Result<Vec<SpatialState>, agentelier_ui_runtime::brp::BrpError> {
    params?;
    Ok(views
        .iter()
        .filter_map(|(entity, canvas)| {
            let scene = canvas.scene.as_ref()?;
            let visible = canvas.visible.as_ref()?;
            let image = targets.get(scene.camera).ok()?.as_image()?;
            Some(SpatialState {
                entity: entity.to_bits(),
                owner: canvas.owner.to_bits(),
                id: canvas.id.clone(),
                camera: scene.camera.to_bits(),
                scene: scene.scene.to_bits(),
                geometry: visible.root.to_bits(),
                layer: scene.layer,
                texture: format!("{:?}", image.id()),
                physical_size: scene.size.map(|size| size.to_array()),
                view: canvas.view,
                drawing: visible.drawing.clone(),
                labels: labels::projections(scene.camera, &labels),
            })
        })
        .collect())
}
