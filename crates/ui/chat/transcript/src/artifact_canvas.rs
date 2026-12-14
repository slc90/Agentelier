use agentelier_ui_chat_session::address_scene;
mod flat;
mod render;

use crate::{artifact_action, artifact_canvas3d};
#[cfg(feature = "brp")]
use agentelier_bridge_connection::Canvas2dDrawing;
use agentelier_bridge_connection::{CANVAS_2D_SIZE, ReplyArtifactDrawing, ReplyArtifactDrawings};
use agentelier_ui_agent_host::InteractiveArtifactRoot;
use bevy::{prelude::*, ui::UiSystems, ui::widget::ViewportNode, window::RequestRedraw};
use bevy_widgetry::canvas::{CanvasPlugin, CanvasView};
use bevy_widgetry_core::offscreen::OffscreenUpdate;
use flat::{CanvasContents, FlatBatch};
pub(super) use render::CanvasRedraw;
#[cfg(feature = "brp")]
pub(super) use render::CanvasRenderState;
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

enum StagedDrawing {
    Flat(FlatBatch),
    Spatial(artifact_canvas3d::StagedSpatial),
}

impl StagedDrawing {
    fn discard(self, world: &mut World) {
        match self {
            Self::Flat(flat) => flat.discard(world),
            Self::Spatial(spatial) => spatial.discard(world),
        }
    }

    fn show(self, world: &mut World) {
        match self {
            Self::Flat(flat) => flat.show(world),
            Self::Spatial(spatial) => spatial.show(world),
        }
    }
}

pub(super) fn install(app: &mut App) {
    render::install(app);
    app.add_plugins(CanvasPlugin)
        .add_systems(
            PostUpdate,
            fit_views.after(UiSystems::Layout).before(OffscreenUpdate),
        )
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
        BackgroundColor({agentelier_ui_theme::WORKSPACE.with_alpha(0.92)})
        Pickable::IGNORE
        @CanvasView { @center: center }
        Node {
            width: percent(100), min_width: px(0), max_width: percent(100),
            aspect_ratio: aspect, flex_shrink: 0.0, overflow: Overflow::clip()
        }
        @address_scene(address.to_owned())
        template(move |_| Ok(Canvas2d { owner, id: id.clone(), visible: None, zoom: 1.0 }))
        template(|_| Ok(CanvasRedraw::default()))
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
        match apply(world, owner, &initial.0) {
            Ok(()) => artifact_action::remember_drawings(world, owner, initial.0),
            Err(error) => artifact_action::set_error(world, owner, Some(error)),
        }
    }
}

pub(super) fn apply(
    world: &mut World,
    owner: Entity,
    drawings: &ReplyArtifactDrawings,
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
                .get(id)
                .ok_or_else(|| format!("找不到二维回复画布 {id:?}"))
                .and_then(|&view| flat::prepare(world, view, drawing))
                .map(|batch| batch.map(StagedDrawing::Flat)),
            ReplyArtifactDrawing::Canvas3d(drawing) => {
                artifact_canvas3d::prepare(world, owner, id, drawing)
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
    if !staged.is_empty() {
        for candidate in staged {
            candidate.show(world);
        }
        world.write_message(RequestRedraw);
    }
    Ok(())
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
        CanvasRedraw::mark(world, entity);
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
    camera: Option<u64>,
    items: BTreeMap<String, u64>,
    zoom: f32,
    drawing: Canvas2dDrawing,
    render: render::CanvasRenderState,
}

#[cfg(feature = "brp")]
fn canvas_states(
    In(params): agentelier_ui_runtime::brp::Request,
    views: Query<(Entity, &Canvas2d, &ViewportNode, &CanvasRedraw)>,
) -> Result<Vec<CanvasState>, agentelier_ui_runtime::brp::BrpError> {
    params?;
    Ok(views
        .iter()
        .filter_map(|(entity, canvas, viewport, redraw)| {
            let visible = canvas.visible.as_ref()?;
            Some(CanvasState {
                entity: entity.to_bits(),
                owner: canvas.owner.to_bits(),
                id: canvas.id.clone(),
                document: visible.document.to_bits(),
                camera: viewport.camera.map(Entity::to_bits),
                items: visible.items(),
                zoom: canvas.zoom,
                drawing: visible.drawing.clone(),
                render: redraw.status(),
            })
        })
        .collect())
}
