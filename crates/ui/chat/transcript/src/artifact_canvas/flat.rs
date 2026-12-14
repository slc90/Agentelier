use super::{Canvas2d, CanvasRedraw};
use agentelier_bridge_connection::{Canvas2dDrawing, ProjectedCanvasGeometry, ProjectedCanvasItem};
use bevy::prelude::*;
use bevy_widgetry::{
    canvas::{
        CanvasContainer, CanvasDocument, CanvasEditToken, CanvasEllipse, CanvasLineCap,
        CanvasLineJoin, CanvasOrder, CanvasPaint, CanvasPath, CanvasPathCommand, CanvasRectangle,
        CanvasStroke, CanvasTextStyle, CanvasView,
    },
    job::JobFailure,
};
#[cfg(feature = "brp")]
use std::collections::BTreeMap;
use std::{collections::HashMap, mem::discriminant};

// The viewport owns the document, but its UI transform is not a world transform.
#[derive(Component)]
#[relationship(relationship_target = ViewDocuments)]
struct DocumentOf(Entity);

#[derive(Component)]
#[relationship_target(relationship = DocumentOf, linked_spawn)]
struct ViewDocuments(Vec<Entity>);

pub(super) struct CanvasContents {
    pub(super) document: Entity,
    pub(super) drawing: Canvas2dDrawing,
    items: Vec<FlatItem>,
}

impl CanvasContents {
    #[cfg(feature = "brp")]
    pub(super) fn items(&self) -> BTreeMap<String, u64> {
        self.items
            .iter()
            .filter(|item| item.part == 0)
            .map(|item| (item.id.clone(), item.entity.to_bits()))
            .collect()
    }
}

struct FlatItem {
    id: String,
    part: usize,
    entity: Entity,
    appearance: Appearance,
}

#[derive(PartialEq)]
struct Appearance {
    geometry: Geometry,
    transform: Transform,
}

#[derive(PartialEq)]
enum Geometry {
    Ellipse(CanvasEllipse, CanvasPaint),
    Rectangle(CanvasRectangle, CanvasPaint),
    Path(CanvasPath, CanvasPaint),
    Text(CanvasTextStyle),
}

pub(super) struct FlatBatch {
    view: Entity,
    contents: CanvasContents,
    new_document: bool,
}

impl FlatBatch {
    pub(super) fn discard(self, world: &mut World) {
        if self.new_document {
            world.despawn(self.contents.document);
        } else {
            rollback(world, self.contents.document);
        }
    }

    pub(super) fn show(self, world: &mut World) {
        let document = self.contents.document;
        if self.new_document {
            CanvasView::set_document_in_world(world, self.view, Some(document)).unwrap_or_else(
                |error| panic!("Cannot show canvas document at {}: {error}", self.view),
            );
        }
        release_history(world, document);
        world
            .get_mut::<Canvas2d>(self.view)
            .unwrap_or_else(|| panic!("Missing reply canvas at {}", self.view))
            .visible = Some(self.contents);
        CanvasRedraw::mark(world, self.view);
    }
}

pub(super) fn prepare(
    world: &mut World,
    view: Entity,
    drawing: &Canvas2dDrawing,
) -> Result<Option<FlatBatch>, String> {
    let canvas = world
        .get::<Canvas2d>(view)
        .unwrap_or_else(|| panic!("Missing reply canvas at {view}"));
    let previous = canvas.visible.as_ref();
    if previous.is_some_and(|visible| &visible.drawing == drawing) {
        return Ok(None);
    }
    let projected = drawing.project()?;
    let plan = EditPlan::new(
        projected,
        previous.map_or(&[], |contents| contents.items.as_slice()),
    );
    let new_document = previous.is_none();
    let document = if let Some(previous) = previous {
        previous.document
    } else {
        let document = world
            .spawn((
                Name::new("ChatReplyCanvas2dDocument"),
                CanvasDocument,
                agentelier_ui_agent_host::InteractiveArtifactRoot,
                DocumentOf(view),
            ))
            .id();
        CanvasDocument::set_history_capacity(world, document, 1).unwrap_or_else(|error| {
            panic!("Cannot set history capacity of reply canvas {document}: {error}")
        });
        document
    };
    let edited = CanvasDocument::edit(world, document, |world, edit| {
        plan.apply(world, document, edit)
    });
    match edited {
        Ok(items) => Ok(Some(FlatBatch {
            view,
            contents: CanvasContents {
                document,
                drawing: drawing.clone(),
                items,
            },
            new_document,
        })),
        Err(error) => {
            if new_document {
                world.despawn(document);
            } else {
                rollback(world, document);
            }
            Err(format!("无法应用二维图元批次：{error}"))
        }
    }
}

fn rollback(world: &mut World, document: Entity) {
    // The public edit API commits changes made before a callback error.
    // The single undo entry remains available until every canvas in the batch has staged.
    if CanvasDocument::can_undo(world, document).unwrap_or_else(|error| {
        panic!("Cannot inspect reply canvas history at {document}: {error}")
    }) {
        let undone = CanvasDocument::undo(world, document)
            .unwrap_or_else(|error| panic!("Cannot roll back reply canvas at {document}: {error}"));
        assert!(undone, "Missing staged reply canvas edit at {document}");
    }
    release_history(world, document);
}

fn release_history(world: &mut World, document: Entity) {
    CanvasDocument::clear_history(world, document)
        .unwrap_or_else(|error| panic!("Cannot clear reply canvas history at {document}: {error}"));
}

struct EditPlan {
    items: Vec<PlannedItem>,
    removed: Vec<RemovedItem>,
    check_order: bool,
}

struct PlannedItem {
    id: String,
    part: usize,
    appearance: Appearance,
    edit: ItemEdit,
}

enum ItemEdit {
    Create,
    Keep(Entity),
    Move(Entity),
    Update { entity: Entity, moved: bool },
}

struct RemovedItem {
    entity: Entity,
    label: bool,
}

impl From<&FlatItem> for RemovedItem {
    fn from(item: &FlatItem) -> Self {
        Self {
            entity: item.entity,
            label: matches!(item.appearance.geometry, Geometry::Text(_)),
        }
    }
}

impl EditPlan {
    fn new(items: Vec<ProjectedCanvasItem>, previous: &[FlatItem]) -> Self {
        let mut by_id: HashMap<_, _> = previous
            .iter()
            .map(|item| ((item.id.clone(), item.part), item))
            .collect();
        let mut removed = Vec::new();
        // Tessellating an entire dense stroke can introduce chords across distant segments.
        // Adjacent pieces share the boundary point and use round caps.
        let max_segments = 32;
        let mut pieces = Vec::with_capacity(items.len());
        for item in items {
            if let ProjectedCanvasGeometry::Path { points, width } = &item.geometry
                && points.len() > max_segments + 1
            {
                for (part, start) in (0..points.len() - 1).step_by(max_segments).enumerate() {
                    let end = (start + max_segments).min(points.len() - 1);
                    pieces.push((
                        part,
                        ProjectedCanvasItem {
                            id: item.id.clone(),
                            color: item.color,
                            geometry: ProjectedCanvasGeometry::Path {
                                points: points[start..=end].to_vec(),
                                width: *width,
                            },
                        },
                    ));
                }
            } else {
                pieces.push((0, item));
            }
        }
        let mut check_order = previous.len() != pieces.len();
        let items = pieces
            .into_iter()
            .enumerate()
            .map(|(index, (part, item))| {
                let ProjectedCanvasItem {
                    id,
                    color,
                    geometry,
                } = item;
                let appearance = Appearance::new(geometry, color);
                let key = (id, part);
                let edit = match by_id.remove(&key) {
                    Some(old)
                        if discriminant(&old.appearance.geometry)
                            == discriminant(&appearance.geometry) =>
                    {
                        check_order |= previous
                            .get(index)
                            .is_none_or(|item| item.entity != old.entity);
                        let moved = old.appearance.transform != appearance.transform;
                        if old.appearance.geometry != appearance.geometry {
                            ItemEdit::Update {
                                entity: old.entity,
                                moved,
                            }
                        } else if moved {
                            ItemEdit::Move(old.entity)
                        } else {
                            ItemEdit::Keep(old.entity)
                        }
                    }
                    old => {
                        if let Some(old) = old {
                            removed.push(RemovedItem::from(old));
                        }
                        check_order = true;
                        ItemEdit::Create
                    }
                };
                PlannedItem {
                    id: key.0,
                    part,
                    appearance,
                    edit,
                }
            })
            .collect();
        removed.extend(by_id.into_values().map(RemovedItem::from));
        Self {
            items,
            removed,
            check_order,
        }
    }

    fn apply(
        self,
        world: &mut World,
        document: Entity,
        edit: CanvasEditToken,
    ) -> Result<Vec<FlatItem>, JobFailure> {
        for item in self.removed {
            if item.label {
                CanvasDocument::remove_text(world, edit, item.entity)?;
            } else {
                CanvasDocument::remove_shape(world, edit, item.entity)?;
            }
        }
        let items = self
            .items
            .into_iter()
            .map(|item| item.apply(world, edit))
            .collect::<Result<Vec<_>, _>>()?;
        if self.check_order {
            let layer = CanvasContainer::Layer(CanvasDocument::default_layer(world, document)?);
            let current = CanvasDocument::item_order(world, document, layer)?;
            let mut existing = current.into_iter();
            let kept = items
                .iter()
                .take_while(|item| existing.any(|entity| entity == item.entity))
                .count();
            for item in &items[kept..] {
                CanvasDocument::reorder_item(world, edit, layer, item.entity, CanvasOrder::Front)?;
            }
        }
        Ok(items)
    }
}

impl PlannedItem {
    fn apply(self, world: &mut World, edit: CanvasEditToken) -> Result<FlatItem, JobFailure> {
        let entity = match self.edit {
            ItemEdit::Create => {
                let entity = self.appearance.create(world, edit)?;
                let name = if self.part == 0 {
                    self.id.clone()
                } else {
                    format!("{} [part {}]", self.id, self.part)
                };
                world.entity_mut(entity).insert(Name::new(name));
                entity
            }
            ItemEdit::Keep(entity) => entity,
            ItemEdit::Move(entity) => {
                CanvasDocument::update_transform(world, edit, entity, self.appearance.transform)?;
                entity
            }
            ItemEdit::Update { entity, moved } => {
                self.appearance.update(world, edit, entity, moved)?;
                entity
            }
        };
        Ok(FlatItem {
            id: self.id,
            part: self.part,
            entity,
            appearance: self.appearance,
        })
    }
}

impl Appearance {
    fn new(
        geometry: ProjectedCanvasGeometry,
        role: agentelier_bridge_connection::ArtifactColor,
    ) -> Self {
        let translation = |[x, y]: [f32; 2]| Transform::from_xyz(x, y, 0.0);
        let color = crate::artifact_reply::artifact_color(role);
        let fill = CanvasPaint {
            fill: Some(color.into()),
            ..default()
        };
        let (geometry, transform) = match geometry {
            ProjectedCanvasGeometry::Ellipse { center, radii } => (
                Geometry::Ellipse(
                    CanvasEllipse {
                        radii: Vec2::from_array(radii),
                    },
                    fill,
                ),
                translation(center),
            ),
            ProjectedCanvasGeometry::Node { center, size } => {
                let size = Vec2::from_array(size);
                let mesh_size = size.max(Vec2::ONE);
                let max_corner_radius = 9.0_f32;
                let radius = max_corner_radius.min(mesh_size.min_element() * 0.5);
                let outline = CanvasStroke {
                    color: agentelier_ui_theme::MUTED.with_alpha(0.65),
                    width: 1.25,
                    cap: CanvasLineCap::Round,
                    join: CanvasLineJoin::Round,
                };
                (
                    Geometry::Rectangle(
                        CanvasRectangle {
                            size: mesh_size,
                            corner_radius: radius,
                        },
                        CanvasPaint {
                            stroke: Some(outline),
                            ..fill
                        },
                    ),
                    translation(center).with_scale((size / mesh_size).extend(1.0)),
                )
            }
            ProjectedCanvasGeometry::Rectangle { center, size } => {
                let size = Vec2::from_array(size);
                let mesh_size = size.max(Vec2::ONE);
                (
                    Geometry::Rectangle(
                        CanvasRectangle {
                            size: mesh_size,
                            corner_radius: 0.0,
                        },
                        fill,
                    ),
                    translation(center).with_scale((size / mesh_size).extend(1.0)),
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
                let paint = CanvasPaint {
                    fill: None,
                    stroke: Some(CanvasStroke {
                        color,
                        width,
                        cap: CanvasLineCap::Round,
                        join: CanvasLineJoin::Round,
                    }),
                    ..default()
                };
                (
                    Geometry::Path(CanvasPath { commands }, paint),
                    Transform::IDENTITY,
                )
            }
            ProjectedCanvasGeometry::Text { at, content, size } => (
                Geometry::Text(CanvasTextStyle {
                    content,
                    font_size: size,
                    color,
                    ..default()
                }),
                translation(at),
            ),
        };
        Self {
            geometry,
            transform,
        }
    }

    fn create(&self, world: &mut World, edit: CanvasEditToken) -> Result<Entity, JobFailure> {
        match &self.geometry {
            Geometry::Ellipse(shape, paint) => {
                CanvasDocument::create_ellipse(world, edit, *shape, self.transform, *paint)
            }
            Geometry::Rectangle(shape, paint) => {
                CanvasDocument::create_rectangle(world, edit, *shape, self.transform, *paint)
            }
            Geometry::Path(shape, paint) => {
                CanvasDocument::create_path(world, edit, shape.clone(), self.transform, *paint)
            }
            Geometry::Text(style) => {
                CanvasDocument::create_text(world, edit, style.clone(), self.transform)
            }
        }
    }

    fn update(
        &self,
        world: &mut World,
        edit: CanvasEditToken,
        item: Entity,
        moved: bool,
    ) -> Result<(), JobFailure> {
        match &self.geometry {
            Geometry::Ellipse(shape, paint) => {
                CanvasDocument::update_ellipse(world, edit, item, *shape, self.transform, *paint)
            }
            Geometry::Rectangle(shape, paint) => {
                CanvasDocument::update_rectangle(world, edit, item, *shape, self.transform, *paint)
            }
            Geometry::Path(shape, paint) => CanvasDocument::update_path(
                world,
                edit,
                item,
                shape.clone(),
                self.transform,
                *paint,
            ),
            Geometry::Text(style) => {
                if moved {
                    CanvasDocument::update_transform(world, edit, item, self.transform)?;
                }
                CanvasDocument::update_text(world, edit, item, style.clone())
            }
        }
    }
}
