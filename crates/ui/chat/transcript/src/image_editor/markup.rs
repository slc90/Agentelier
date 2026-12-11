use agentelier_bridge_connection::{
    ImageComment, ImageEditOperation, ImagePoint, ImageStroke, MarkupColor,
};
use bevy::{prelude::*, text::LineBreak};
use bevy_widgetry::scene::WidgetrySceneCommandsExt;

const MAX_ITEMS: usize = 96;
const MAX_POINTS: usize = 8192;
const MAX_HISTORY: usize = 32;
const HIT_RADIUS: f32 = 0.026;
const ELLIPSE_SEGMENTS: usize = 32;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Tool {
    Select,
    #[default]
    Pen,
    Text,
    Rectangle,
    Ellipse,
    Eraser,
}

#[derive(Clone, PartialEq)]
enum Annotation {
    Path {
        points: ImageStroke,
        color: MarkupColor,
    },
    Label(Label),
}

#[derive(Clone, PartialEq)]
struct Label {
    point: ImagePoint,
    value: String,
    color: MarkupColor,
}

enum Gesture {
    Pen,
    Shape {
        origin: Vec2,
    },
    Move {
        index: usize,
        origin: Vec2,
        before: Annotation,
    },
    Erase,
}

#[derive(Default)]
pub(super) struct Markup {
    pub(super) tool: Tool,
    pub(super) color: MarkupColor,
    pub(super) text_point: Option<ImagePoint>,
    items: Vec<Annotation>,
    undo: Vec<Vec<Annotation>>,
    redo: Vec<Vec<Annotation>>,
    gesture: Option<Gesture>,
    selected: Option<usize>,
}

impl Markup {
    fn checkpoint(&mut self) {
        if self.undo.len() == MAX_HISTORY {
            self.undo.remove(0);
        }
        self.undo.push(self.items.clone());
        self.redo.clear();
    }

    pub(super) fn can_undo(&self) -> bool {
        !self.undo.is_empty() && self.gesture.is_none() && self.text_point.is_none()
    }

    pub(super) fn can_redo(&self) -> bool {
        !self.redo.is_empty() && self.gesture.is_none() && self.text_point.is_none()
    }

    pub(super) fn undo(&mut self) {
        if self.can_undo()
            && let Some(before) = self.undo.pop()
        {
            self.redo.push(std::mem::replace(&mut self.items, before));
            self.selected = None;
        }
    }

    pub(super) fn redo(&mut self) {
        if self.can_redo()
            && let Some(after) = self.redo.pop()
        {
            self.undo.push(std::mem::replace(&mut self.items, after));
            self.selected = None;
        }
    }

    pub(super) fn set_color(&mut self, color: MarkupColor) {
        self.color = color;
        if let Some(index) = self.selected {
            self.checkpoint();
            match &mut self.items[index] {
                Annotation::Path { color: current, .. } => *current = color,
                Annotation::Label(label) => label.color = color,
            }
        }
    }

    pub(super) fn can_add_label(&self) -> bool {
        self.items.len() < MAX_ITEMS
    }

    pub(super) fn confirm_label(&mut self, value: String) {
        if let Some(point) = self.text_point.take() {
            self.checkpoint();
            self.items.push(Annotation::Label(Label {
                point,
                value,
                color: self.color,
            }));
        }
    }

    pub(super) fn begin(&mut self, point: ImagePoint) -> bool {
        if self.text_point.is_some() {
            return false;
        }
        let origin = position(point);
        self.selected = None;
        self.gesture = match self.tool {
            Tool::Text => None,
            Tool::Select => {
                self.selected = self.hit(origin);
                self.selected.map(|index| Gesture::Move {
                    index,
                    origin,
                    before: self.items[index].clone(),
                })
            }
            Tool::Eraser => {
                if let Some(index) = self.hit(origin) {
                    self.checkpoint();
                    self.items.remove(index);
                }
                Some(Gesture::Erase)
            }
            tool if self.items.len() < MAX_ITEMS
                && self.point_count() + ELLIPSE_SEGMENTS < MAX_POINTS =>
            {
                self.checkpoint();
                self.items.push(Annotation::Path {
                    points: vec![point],
                    color: self.color,
                });
                Some(if tool == Tool::Pen {
                    Gesture::Pen
                } else {
                    Gesture::Shape { origin }
                })
            }
            _ => None,
        };
        self.gesture.is_some()
    }

    pub(super) fn drag(&mut self, point: ImagePoint) {
        let position = position(point);
        let can_extend = self.point_count() < MAX_POINTS;
        match &self.gesture {
            Some(Gesture::Pen) if can_extend => {
                if let Some(Annotation::Path { points, .. }) = self.items.last_mut()
                    && points.last() != Some(&point)
                {
                    points.push(point);
                }
            }
            Some(Gesture::Shape { origin }) => {
                if let Some(Annotation::Path { points, .. }) = self.items.last_mut() {
                    *points = shape(self.tool, *origin, position);
                }
            }
            Some(Gesture::Move {
                index,
                origin,
                before,
            }) => {
                self.items[*index] = before.translated(position - *origin);
            }
            Some(Gesture::Erase) => {
                if let Some(index) = self.hit(position) {
                    self.checkpoint();
                    self.items.remove(index);
                }
            }
            _ => {}
        }
    }

    pub(super) fn finish(&mut self) {
        if let Some(Gesture::Move { index, before, .. }) = self.gesture.take()
            && self.items[index] != before
        {
            let after = std::mem::replace(&mut self.items[index], before);
            self.checkpoint();
            self.items[index] = after;
        }
    }

    pub(super) fn operation(&self) -> Option<ImageEditOperation> {
        if self.items.is_empty() || self.text_point.is_some() || self.gesture.is_some() {
            return None;
        }
        let (strokes, colors) = self.paths(false);
        let labels = self
            .items
            .iter()
            .filter_map(|item| match item {
                Annotation::Label(label) => Some(ImageComment {
                    point: label.point,
                    text: label.value.clone(),
                }),
                Annotation::Path { .. } => None,
            })
            .collect();
        Some(ImageEditOperation::Markup {
            strokes,
            colors,
            labels,
        })
    }

    pub(super) fn paths(&self, show_selection: bool) -> (Vec<ImageStroke>, Vec<MarkupColor>) {
        let (mut strokes, mut colors): (Vec<_>, Vec<_>) = self
            .items
            .iter()
            .filter_map(|item| match item {
                Annotation::Path { points, color } => Some((points.clone(), *color)),
                Annotation::Label(_) => None,
            })
            .unzip();
        if show_selection && let Some(index) = self.selected {
            let (min, max) = self.items[index].bounds();
            strokes.push(rectangle(
                (min - 0.013).max(Vec2::ZERO),
                (max + 0.013).min(Vec2::ONE),
            ));
            colors.push(MarkupColor::White);
        }
        (strokes, colors)
    }

    fn point_count(&self) -> usize {
        self.items
            .iter()
            .map(|item| match item {
                Annotation::Path { points, .. } => points.len(),
                Annotation::Label(_) => 0,
            })
            .sum()
    }

    fn hit(&self, point: Vec2) -> Option<usize> {
        self.items.iter().rposition(|item| item.hit(point))
    }
}

impl Annotation {
    fn bounds(&self) -> (Vec2, Vec2) {
        match self {
            Self::Path { points, .. } => points
                .iter()
                .copied()
                .map(position)
                .fold((Vec2::ONE, Vec2::ZERO), |(min, max), point| {
                    (min.min(point), max.max(point))
                }),
            Self::Label(label) => {
                let point = position(label.point);
                (
                    point,
                    (point + Vec2::new(0.016 * label.value.chars().count() as f32, 0.033))
                        .min(Vec2::ONE),
                )
            }
        }
    }

    fn translated(&self, delta: Vec2) -> Self {
        let (min, max) = self.bounds();
        let delta = delta.clamp(-min, Vec2::ONE - max);
        match self {
            Self::Path { points, color } => Self::Path {
                points: points
                    .iter()
                    .map(|point| image_point(position(*point) + delta))
                    .collect(),
                color: *color,
            },
            Self::Label(label) => Self::Label(Label {
                point: image_point(position(label.point) + delta),
                ..label.clone()
            }),
        }
    }

    fn hit(&self, point: Vec2) -> bool {
        match self {
            Self::Label(_) => {
                let (min, max) = self.bounds();
                point.cmpge(min - HIT_RADIUS).all() && point.cmple(max + HIT_RADIUS).all()
            }
            Self::Path { points, .. } => {
                if points.len() == 1 {
                    return point.distance(position(points[0])) <= HIT_RADIUS;
                }
                points.windows(2).any(|edge| {
                    let start = position(edge[0]);
                    let line = position(edge[1]) - start;
                    let along = ((point - start).dot(line)
                        / line.length_squared().max(f32::EPSILON))
                    .clamp(0.0, 1.0);
                    point.distance(start + along * line) <= HIT_RADIUS
                })
            }
        }
    }
}

fn position(point: ImagePoint) -> Vec2 {
    Vec2::new(point.x, point.y)
}

fn image_point(point: Vec2) -> ImagePoint {
    ImagePoint {
        x: point.x,
        y: point.y,
    }
}

fn rectangle(a: Vec2, b: Vec2) -> ImageStroke {
    [a, Vec2::new(b.x, a.y), b, Vec2::new(a.x, b.y), a]
        .map(image_point)
        .into()
}

fn shape(tool: Tool, a: Vec2, b: Vec2) -> ImageStroke {
    if tool != Tool::Ellipse {
        return rectangle(a, b);
    }
    let center = (a + b) * 0.5;
    let radius = (b - a) * 0.5;
    (0..=ELLIPSE_SEGMENTS)
        .map(|step| {
            let angle = step as f32 / ELLIPSE_SEGMENTS as f32 * std::f32::consts::TAU;
            image_point(center + Vec2::from_angle(angle) * radius)
        })
        .collect()
}

#[derive(Clone, Default, Component)]
pub(super) struct LabelLayer(Vec<Label>);

pub(super) fn label_layer() -> impl Scene {
    bsn! {
        LabelLayer Pickable::IGNORE
        Node { position_type: PositionType::Absolute, width: percent(100), height: percent(100), overflow: Overflow::clip() }
    }
}

pub(super) fn render_labels(
    editors: Query<(&super::ImageEditor, &super::EditorParts), Changed<super::ImageEditor>>,
    children: Query<&Children>,
    mut layers: Query<&mut LabelLayer>,
    mut commands: Commands,
) {
    for (editor, parts) in &editors {
        let Some(parent) = children
            .get(parts.surface)
            .ok()
            .and_then(|children| children.iter().find(|child| layers.contains(*child)))
        else {
            continue;
        };
        let labels = if editor.drawing.markup_mode() {
            editor
                .drawing
                .markup
                .items
                .iter()
                .filter_map(|item| match item {
                    Annotation::Label(label) => Some(label.clone()),
                    Annotation::Path { .. } => None,
                })
                .collect()
        } else {
            Vec::new()
        };
        let mut layer = layers
            .get_mut(parent)
            .unwrap_or_else(|error| panic!("Missing image annotation labels: {error}"));
        if layer.0 == labels {
            continue;
        }
        layer.0 = labels;
        commands.entity(parent).despawn_related::<Children>();
        for label in &layer.0 {
            let label = label.clone();
            let [r, g, b] = label.color.rgb();
            commands.spawn_scene_with_error_handler(bsn! {
                Name("ChatImageMarkupLabel")
                ChildOf(parent) Pickable::IGNORE
                Node { position_type: PositionType::Absolute, left: percent(label.point.x * 100.0), top: percent(label.point.y * 100.0) }
                Text({label.value.clone()}) TextColor(Color::srgb_u8(r, g, b))
                TextFont { font_size: FontSize::Px(18.0) }
                TextLayout::linebreak(LineBreak::NoWrap)
            });
        }
    }
}
