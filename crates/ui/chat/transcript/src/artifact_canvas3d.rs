mod controls;
mod geometry;
mod labels;

use crate::{artifact_action, artifacts::address_scene};
use agentelier_bridge_connection::{
    Canvas3dDrawing, Canvas3dView, ProjectedSpatialGeometry, ProjectedSpatialItem,
};
use agentelier_ui_agent_host::{InteractiveArtifactRoot, MountedReplyArtifact};
use agentelier_ui_theme::REPLY_ARTIFACT_GAP;
use bevy::{
    camera::visibility::{RenderLayers, VisibilitySystems},
    core_pipeline::tonemapping::{DebandDither, Tonemapping},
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
use geometry::{GeometryLayer, RenderedGeometry};
use std::collections::{BTreeMap, HashMap, HashSet};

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
    geometry: GeometryLayer,
    labels: Entity,
    items: BTreeMap<String, RenderedItem>,
    drawing: Canvas3dDrawing,
}

enum RenderedItem {
    Geometry(RenderedGeometry),
    Label(Entity),
}

impl RenderedItem {
    fn entity(&self) -> Entity {
        match self {
            Self::Geometry(shape) => shape.root(),
            Self::Label(entity) => *entity,
        }
    }
}

struct ItemChange {
    item: ProjectedSpatialItem,
    geometry_changed: bool,
    staged_label: Option<Entity>,
}

impl SpatialContents {
    fn apply(&mut self, world: &mut World, change: ItemChange) {
        let ItemChange {
            item,
            geometry_changed,
            staged_label,
        } = change;
        let ProjectedSpatialItem {
            id,
            color,
            geometry,
        } = item;
        let previous = self.items.remove(&id);
        let next = match geometry {
            ProjectedSpatialGeometry::Label { at, content, size } => {
                if let Some(RenderedItem::Label(entity)) = previous {
                    labels::update(world, entity, at, content, color, size);
                    RenderedItem::Label(entity)
                } else {
                    if let Some(previous) = previous {
                        world.despawn(previous.entity());
                    }
                    RenderedItem::Label(
                        staged_label.unwrap_or_else(|| panic!("Missing staged label {id:?}")),
                    )
                }
            }
            geometry => {
                let mut shape = match previous {
                    Some(RenderedItem::Geometry(shape)) => shape,
                    other => {
                        if let Some(other) = other {
                            world.despawn(other.entity());
                        }
                        self.geometry.create(world, &id)
                    }
                };
                self.geometry
                    .update(world, &mut shape, color, geometry, geometry_changed);
                RenderedItem::Geometry(shape)
            }
        };
        self.items.insert(id, next);
    }
}

#[derive(Component, Clone, ExtractComponent)]
#[extract_app(RenderApp)]
struct SpatialCamera;

#[derive(Resource)]
struct PipelineWake(Box<dyn Fn() + Send + Sync>);

pub(super) struct StagedSpatial {
    viewport: Entity,
    initial: Option<SpatialContents>,
    changes: Vec<ItemChange>,
    removed: Vec<String>,
    drawing: Canvas3dDrawing,
}

impl StagedSpatial {
    pub(super) fn discard(self, world: &mut World) {
        for change in self.changes {
            if let Some(label) = change.staged_label {
                world.despawn(label);
            }
        }
        if let Some(initial) = self.initial {
            world.despawn(initial.geometry.root());
            world.despawn(initial.labels);
        }
    }

    pub(super) fn show(self, world: &mut World) {
        let mut contents = world
            .get_mut::<SpatialCanvas>(self.viewport)
            .unwrap_or_else(|| panic!("Missing spatial canvas at {}", self.viewport))
            .visible
            .take()
            .or(self.initial)
            .unwrap_or_else(|| panic!("Missing spatial contents at {}", self.viewport));
        for id in self.removed {
            let item = contents
                .items
                .remove(&id)
                .unwrap_or_else(|| panic!("Missing spatial item {id:?}"));
            world.despawn(item.entity());
        }
        for change in self.changes {
            contents.apply(world, change);
        }
        contents
            .geometry
            .retain_materials(contents.items.values().filter_map(|item| match item {
                RenderedItem::Geometry(shape) => Some(shape),
                RenderedItem::Label(_) => None,
            }));
        contents.drawing = self.drawing;
        world
            .get_mut::<SpatialCanvas>(self.viewport)
            .unwrap_or_else(|| panic!("Missing spatial canvas at {}", self.viewport))
            .visible = Some(contents);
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
    let previous: HashMap<_, _> = canvas
        .visible
        .iter()
        .flat_map(|contents| {
            contents
                .drawing
                .items
                .iter()
                .map(|item| (item.id.as_str(), item))
        })
        .collect();
    let present: HashSet<_> = drawing.items.iter().map(|item| item.id.as_str()).collect();
    let removed = previous
        .keys()
        .filter(|id| !present.contains(*id))
        .map(|id| (*id).to_owned())
        .collect();
    let changes = projected
        .into_iter()
        .zip(&drawing.items)
        .filter_map(|(item, raw)| {
            let old = previous.get(raw.id.as_str()).copied();
            if old == Some(raw) {
                return None;
            }
            Some(ItemChange {
                item,
                geometry_changed: old.is_none_or(|old| old.geometry != raw.geometry),
                staged_label: None,
            })
        })
        .collect::<Vec<_>>();
    let overlay = canvas.visible.as_ref().map(|contents| contents.labels);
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
    let initial = if overlay.is_none() {
        let mut overlay = world.spawn_empty();
        let label_layer = overlay.id();
        if let Err(error) = apply_scene(
            &mut overlay,
            bsn! {
                Name("ChatReplyCanvas3dLabels")
                Pickable::IGNORE
                ChildOf(viewport)
                Node { position_type: PositionType::Absolute,
                    left: px(0), right: px(0), top: px(0), bottom: px(0) }
            },
        ) {
            world.despawn(label_layer);
            return Err(format!("无法构建三维画布标签：{error}"));
        }
        Some(SpatialContents {
            geometry: GeometryLayer::new(world, scene, layer),
            labels: label_layer,
            items: BTreeMap::new(),
            drawing: Canvas3dDrawing { items: Vec::new() },
        })
    } else {
        None
    };
    let parent = overlay
        .or_else(|| initial.as_ref().map(|contents| contents.labels))
        .unwrap_or_else(|| panic!("Missing spatial label layer at {viewport}"));
    let mut staged = StagedSpatial {
        viewport,
        initial,
        changes,
        removed,
        drawing,
    };
    for change in &mut staged.changes {
        let ProjectedSpatialGeometry::Label { at, content, size } = &change.item.geometry else {
            continue;
        };
        let existing = world
            .get::<SpatialCanvas>(viewport)
            .and_then(|canvas| canvas.visible.as_ref())
            .and_then(|contents| contents.items.get(&change.item.id));
        if matches!(existing, Some(RenderedItem::Label(_))) {
            continue;
        }
        let mut entity = world.spawn(ChildOf(parent));
        change.staged_label = Some(entity.id());
        let scene = labels::scene(
            camera,
            change.item.id.clone(),
            *at,
            content.clone(),
            change.item.color,
            *size,
            &font,
        );
        if let Err(error) = apply_scene(&mut entity, scene) {
            staged.discard(world);
            return Err(format!("无法构建三维画布标签：{error}"));
        }
    }
    Ok(Some(staged))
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
    items: BTreeMap<String, u64>,
    materials: usize,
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
                geometry: visible.geometry.root().to_bits(),
                items: visible
                    .items
                    .iter()
                    .map(|(id, item)| (id.clone(), item.entity().to_bits()))
                    .collect(),
                materials: visible.geometry.material_count(),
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
