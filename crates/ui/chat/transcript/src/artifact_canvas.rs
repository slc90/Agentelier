use crate::{artifact_action, artifact_canvas3d, artifacts::address_scene};
use agentelier_bridge_connection::{
    CANVAS_2D_SIZE, Canvas2dDrawing, ProjectedCanvasGeometry, ProjectedCanvasItem,
    ReplyArtifactDrawing, ReplyArtifactDrawings,
};
use agentelier_ui_agent_host::InteractiveArtifactRoot;
use bevy::{prelude::*, ui::UiSystems, ui::widget::ViewportNode, window::RequestRedraw};
use bevy_widgetry::canvas::{
    CanvasDocument, CanvasEditToken, CanvasEllipse, CanvasLineCap, CanvasLineJoin, CanvasPaint,
    CanvasPath, CanvasPathCommand, CanvasPlugin, CanvasRectangle, CanvasStroke, CanvasTextStyle,
    CanvasView,
};
use bevy_widgetry::job::JobFailure;
use std::collections::BTreeMap;

#[derive(Component)]
pub(super) struct InitialDrawings(pub ReplyArtifactDrawings);

#[derive(Component)]
struct Canvas2d {
    owner: Entity,
    id: String,
    visible: Option<CanvasContents>,
    zoom: f32,
}

struct CanvasContents {
    document: Entity,
    drawing: Canvas2dDrawing,
}

enum StagedDrawing {
    Flat {
        view: Entity,
        contents: CanvasContents,
    },
    Spatial(artifact_canvas3d::StagedSpatial),
}

impl StagedDrawing {
    fn discard(self, world: &mut World) {
        match self {
            Self::Flat { contents, .. } => {
                world.despawn(contents.document);
            }
            Self::Spatial(spatial) => spatial.discard(world),
        }
    }

    fn show(self, world: &mut World) {
        match self {
            Self::Flat { view, contents } => {
                CanvasView::set_document_in_world(world, view, Some(contents.document))
                    .unwrap_or_else(|error| {
                        panic!("Cannot show canvas document at {view}: {error}")
                    });
                let previous = world
                    .get_mut::<Canvas2d>(view)
                    .unwrap_or_else(|| panic!("Missing reply canvas at {view}"))
                    .visible
                    .replace(contents);
                if let Some(previous) = previous {
                    world.despawn(previous.document);
                }
            }
            Self::Spatial(spatial) => spatial.show(world),
        }
    }
}

pub(super) fn install(app: &mut App) {
    app.add_plugins(CanvasPlugin)
        .add_systems(PostUpdate, fit_views.after(UiSystems::Layout))
        .add_systems(Last, mark_render_scenes);
    #[cfg(feature = "brp")]
    agentelier_ui_runtime::brp::register_method(
        app,
        "chat_reply_canvases_2d",
        "Read mounted reply canvas documents, shapes, bounds and applied drawings.",
        canvas_states,
    );
}

fn mark_render_scenes(
    views: Query<&ViewportNode, (With<Canvas2d>, Changed<ViewportNode>)>,
    parents: Query<&ChildOf>,
    mut commands: Commands,
) {
    for view in &views {
        if let Some(camera) = view.camera
            && let Ok(scene) = parents.get(camera)
        {
            commands
                .entity(scene.parent())
                .insert(InteractiveArtifactRoot);
        }
    }
}

pub(super) fn scene(owner: Entity, id: String, address: &str) -> impl Scene + use<> {
    let aspect = Some(CANVAS_2D_SIZE[0] / CANVAS_2D_SIZE[1]);
    let center = Vec2::from_array(CANVAS_2D_SIZE) * 0.5;
    bsn! {
        Name("ChatReplyCanvas2d")
        Pickable::IGNORE
        @CanvasView { @center: center }
        Node {
            width: percent(100), min_width: px(0), max_width: percent(100),
            aspect_ratio: aspect, flex_shrink: 0.0, overflow: Overflow::clip()
        }
        @address_scene(address.to_owned())
        template(move |_| Ok(Canvas2d { owner, id: id.clone(), visible: None, zoom: 1.0 }))
    }
}

pub(super) fn mount(world: &mut World) {
    let owners: Vec<_> = world
        .query_filtered::<Entity, With<InitialDrawings>>()
        .iter(world)
        .collect();
    for owner in owners {
        let initial = world
            .entity_mut(owner)
            .take::<InitialDrawings>()
            .unwrap_or_else(|| panic!("Initial drawings disappeared from {owner}"));
        if let Err(error) = apply(world, owner, initial.0) {
            artifact_action::set_error(world, owner, Some(error));
        }
    }
}

pub(super) fn apply(
    world: &mut World,
    owner: Entity,
    drawings: ReplyArtifactDrawings,
) -> Result<(), String> {
    if drawings.is_empty() {
        return Ok(());
    }
    let views: BTreeMap<_, _> = world
        .query::<(Entity, &Canvas2d)>()
        .iter(world)
        .filter(|(_, canvas)| canvas.owner == owner)
        .map(|(entity, canvas)| (canvas.id.clone(), entity))
        .collect();
    let mut staged = Vec::new();
    for (id, drawing) in drawings {
        let candidate = match drawing {
            ReplyArtifactDrawing::Canvas2d(drawing) => views
                .get(&id)
                .ok_or_else(|| format!("找不到二维回复画布 {id:?}"))
                .and_then(|&view| prepare_flat(world, view, drawing)),
            ReplyArtifactDrawing::Canvas3d(drawing) => {
                artifact_canvas3d::prepare(world, owner, &id, drawing)
                    .map(|candidate| candidate.map(StagedDrawing::Spatial))
            }
        };
        match candidate {
            Ok(Some(candidate)) => staged.push(candidate),
            Ok(None) => {}
            Err(error) => {
                for candidate in staged {
                    candidate.discard(world);
                }
                return Err(format!("画布 {id:?}：{error}"));
            }
        }
    }
    for candidate in staged {
        candidate.show(world);
    }
    world.write_message(RequestRedraw);
    Ok(())
}

fn prepare_flat(
    world: &mut World,
    view: Entity,
    drawing: Canvas2dDrawing,
) -> Result<Option<StagedDrawing>, String> {
    if world
        .get::<Canvas2d>(view)
        .and_then(|canvas| canvas.visible.as_ref())
        .is_some_and(|visible| visible.drawing == drawing)
    {
        return Ok(None);
    }
    build_document(world, view, drawing)
        .map(|contents| Some(StagedDrawing::Flat { view, contents }))
}

fn build_document(
    world: &mut World,
    view: Entity,
    drawing: Canvas2dDrawing,
) -> Result<CanvasContents, String> {
    let items = drawing.project()?;
    let document = world
        .spawn((
            Name::new("ChatReplyCanvas2dDocument"),
            CanvasDocument,
            ChildOf(view),
        ))
        .id();
    let created = CanvasDocument::edit(world, document, |world, edit| {
        items.into_iter().try_for_each(|item| {
            let ProjectedCanvasItem {
                id,
                color,
                geometry,
            } = item;
            let entity = create_item(
                world,
                edit,
                Color::srgb_u8(color[0], color[1], color[2]),
                geometry,
            )?;
            world.entity_mut(entity).insert(Name::new(id));
            Ok(())
        })
    });
    match created {
        Ok(()) => Ok(CanvasContents { document, drawing }),
        Err(error) => {
            world.despawn(document);
            Err(format!("无法构造图元批次：{error}"))
        }
    }
}

fn create_item(
    world: &mut World,
    edit: CanvasEditToken,
    color: Color,
    geometry: ProjectedCanvasGeometry,
) -> Result<Entity, JobFailure> {
    let transform = |[x, y]: [f32; 2]| Transform::from_xyz(x, y, 0.0);
    let fill = CanvasPaint {
        fill: Some(color.into()),
        ..default()
    };
    match geometry {
        ProjectedCanvasGeometry::Ellipse { center, radii } => CanvasDocument::create_ellipse(
            world,
            edit,
            CanvasEllipse {
                radii: Vec2::from_array(radii),
            },
            transform(center),
            fill,
        ),
        ProjectedCanvasGeometry::Rectangle { center, size } => {
            let size = Vec2::from_array(size);
            let geometry_size = size.max(Vec2::ONE);
            CanvasDocument::create_rectangle(
                world,
                edit,
                CanvasRectangle {
                    size: geometry_size,
                    corner_radius: 0.0,
                },
                transform(center).with_scale((size / geometry_size).extend(1.0)),
                fill,
            )
        }
        ProjectedCanvasGeometry::Path { points, width } => {
            let mut points = points.into_iter().map(Vec2::from_array);
            let first = points
                .next()
                .unwrap_or_else(|| panic!("Validated canvas path has no first point"));
            let commands = std::iter::once(CanvasPathCommand::MoveTo(first))
                .chain(points.map(CanvasPathCommand::LineTo))
                .collect();
            let stroke = CanvasStroke {
                color,
                width,
                cap: CanvasLineCap::Round,
                join: CanvasLineJoin::Round,
            };
            let paint = CanvasPaint {
                fill: None,
                stroke: Some(stroke),
                ..default()
            };
            CanvasDocument::create_path(
                world,
                edit,
                CanvasPath { commands },
                Transform::IDENTITY,
                paint,
            )
        }
        ProjectedCanvasGeometry::Text { at, content, size } => CanvasDocument::create_text(
            world,
            edit,
            CanvasTextStyle {
                content,
                font_size: size,
                color,
                ..default()
            },
            transform(at),
        ),
    }
}

fn fit_views(world: &mut World) {
    let plane = Vec2::from_array(CANVAS_2D_SIZE);
    let updates: Vec<_> = world
        .query_filtered::<(Entity, &Canvas2d, &ComputedNode), Changed<ComputedNode>>()
        .iter(world)
        .filter_map(|(entity, canvas, node)| {
            let size = node.size() * node.inverse_scale_factor();
            let zoom = (size / plane).min_element().clamp(0.1, 10.0);
            (size.min_element() > 0.0 && (zoom - canvas.zoom).abs() > f32::EPSILON)
                .then_some((entity, zoom))
        })
        .collect();
    for (entity, zoom) in updates {
        CanvasView::set_zoom_in_world(world, entity, zoom)
            .unwrap_or_else(|error| panic!("Cannot fit reply canvas at {entity}: {error}"));
        world
            .get_mut::<Canvas2d>(entity)
            .unwrap_or_else(|| panic!("Missing reply canvas at {entity}"))
            .zoom = zoom;
        world.write_message(RequestRedraw);
    }
}

#[cfg(feature = "brp")]
#[derive(serde::Serialize, schemars::JsonSchema)]
struct CanvasState {
    entity: u64,
    owner: u64,
    id: String,
    document: u64,
    items: BTreeMap<String, u64>,
    zoom: f32,
    drawing: Canvas2dDrawing,
}

#[cfg(feature = "brp")]
fn canvas_states(
    In(params): agentelier_ui_runtime::brp::Request,
    views: Query<(Entity, &Canvas2d)>,
    documents: Query<&Children, With<CanvasDocument>>,
    items: Query<&Name, With<bevy_widgetry::canvas::CanvasItem>>,
) -> Result<Vec<CanvasState>, agentelier_ui_runtime::brp::BrpError> {
    params?;
    Ok(views
        .iter()
        .filter_map(|(entity, canvas)| {
            let visible = canvas.visible.as_ref()?;
            Some(CanvasState {
                entity: entity.to_bits(),
                owner: canvas.owner.to_bits(),
                id: canvas.id.clone(),
                document: visible.document.to_bits(),
                items: documents
                    .get(visible.document)
                    .ok()
                    .into_iter()
                    .flatten()
                    .filter_map(|entity| {
                        items
                            .get(*entity)
                            .ok()
                            .map(|name| (name.to_string(), entity.to_bits()))
                    })
                    .collect(),
                zoom: canvas.zoom,
                drawing: visible.drawing.clone(),
            })
        })
        .collect())
}
