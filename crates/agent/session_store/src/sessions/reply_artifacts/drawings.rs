use super::{ArtifactColor, Canvas3dDrawing, spatial::Canvas3dGeometry};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

pub type ReplyArtifactDrawings = BTreeMap<String, ReplyArtifactDrawing>;
pub const CANVAS_2D_SIZE: [f32; 2] = [512.0, 256.0];

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReplyArtifactDrawing {
    Canvas2d(Canvas2dDrawing),
    Canvas3d(Canvas3dDrawing),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DrawingKind {
    Canvas2d,
    Canvas3d,
}

pub(super) type DrawingPositions = BTreeMap<String, Vec<(ItemSelector, ItemPosition)>>;

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(super) enum ItemSelector {
    Index(usize),
    Id(String),
}

#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum ItemPosition {
    Flat([f32; 2]),
    Spatial([f32; 3]),
}

impl ReplyArtifactDrawing {
    pub(super) fn kind(&self) -> DrawingKind {
        match self {
            Self::Canvas2d(_) => DrawingKind::Canvas2d,
            Self::Canvas3d(_) => DrawingKind::Canvas3d,
        }
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        match self {
            Self::Canvas2d(drawing) => drawing.project().map(|_| ()),
            Self::Canvas3d(drawing) => drawing.project().map(|_| ()),
        }
    }

    pub(super) fn move_items(
        &mut self,
        positions: Vec<(ItemSelector, ItemPosition)>,
    ) -> Result<(), String> {
        match self {
            Self::Canvas2d(drawing) => apply_positions(
                &mut drawing.items,
                positions,
                |item| &item.id,
                |item, position| {
                    let ItemPosition::Flat(position) = position else {
                        return Err("二维坐标必须包含两个分量");
                    };
                    match &mut item.geometry {
                        Canvas2dGeometry::Point { at, .. } | Canvas2dGeometry::Text { at, .. } => {
                            *at = position;
                        }
                        Canvas2dGeometry::Circle { center, .. }
                        | Canvas2dGeometry::Ellipse { center, .. }
                        | Canvas2dGeometry::Node { center, .. }
                        | Canvas2dGeometry::Rectangle { center, .. } => *center = position,
                        _ => return Err("该图元没有单一位置，请提交包含其几何数据的完整批次"),
                    }
                    Ok(())
                },
            ),
            Self::Canvas3d(drawing) => apply_positions(
                &mut drawing.items,
                positions,
                |item| &item.id,
                |item, position| {
                    let ItemPosition::Spatial(position) = position else {
                        return Err("三维坐标必须包含三个分量");
                    };
                    match &mut item.geometry {
                        Canvas3dGeometry::Point { at, .. } | Canvas3dGeometry::Label { at, .. } => {
                            *at = position;
                        }
                        _ => return Err("该图元没有单一位置，请提交包含其几何数据的完整批次"),
                    }
                    Ok(())
                },
            ),
        }
    }
}

fn apply_positions<I>(
    items: &mut [I],
    positions: Vec<(ItemSelector, ItemPosition)>,
    id: impl Fn(&I) -> &str,
    apply: impl Fn(&mut I, ItemPosition) -> Result<(), &'static str>,
) -> Result<(), String> {
    let mut named = None;
    let indexed: Vec<_> = positions
        .into_iter()
        .map(|(selector, position)| {
            let index = match &selector {
                ItemSelector::Index(index) => Some(*index).filter(|index| *index < items.len()),
                ItemSelector::Id(wanted) => named
                    .get_or_insert_with(|| {
                        items
                            .iter()
                            .enumerate()
                            .map(|(index, item)| (id(item), index))
                            .collect::<HashMap<_, _>>()
                    })
                    .get(wanted.as_str())
                    .copied(),
            };
            let index = index.ok_or_else(|| format!("找不到位置更新引用的图元 {selector:?}"))?;
            Ok((index, position))
        })
        .collect::<Result<_, String>>()?;
    let mut touched = HashSet::with_capacity(indexed.len());
    for (index, position) in indexed {
        let item = &mut items[index];
        if !touched.insert(index) {
            return Err(format!("图元 {:?} 的位置重复设置", id(item)));
        }
        apply(item, position).map_err(|error| format!("图元 {:?}：{error}", id(item)))?;
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Canvas2dDrawing {
    #[schemars(description = "Increasing horizontal task coordinate bounds.")]
    pub x: [f32; 2],
    #[schemars(description = "Increasing vertical task coordinate bounds. The Y axis points up.")]
    pub y: [f32; 2],
    pub items: Vec<Canvas2dItem>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Canvas2dItem {
    pub id: String,
    #[schemars(
        description = "Fill, stroke or text color as a theme role or exact #RRGGBB. Omit for themed defaults."
    )]
    pub color: Option<String>,
    pub geometry: Canvas2dGeometry,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Canvas2dGeometry {
    Point {
        at: [f32; 2],
        radius: Option<f32>,
    },
    Line {
        from: [f32; 2],
        to: [f32; 2],
        width: Option<f32>,
    },
    Path {
        points: Vec<[f32; 2]>,
        width: Option<f32>,
    },
    Circle {
        center: [f32; 2],
        radius: f32,
    },
    Ellipse {
        center: [f32; 2],
        radii: [f32; 2],
    },
    Node {
        center: [f32; 2],
        size: [f32; 2],
    },
    Rectangle {
        center: [f32; 2],
        size: [f32; 2],
    },
    Text {
        at: [f32; 2],
        content: String,
        size: Option<f32>,
    },
}

pub struct ProjectedCanvasItem {
    pub id: String,
    pub color: ArtifactColor,
    pub geometry: ProjectedCanvasGeometry,
}

pub enum ProjectedCanvasGeometry {
    Ellipse {
        center: [f32; 2],
        radii: [f32; 2],
    },
    Node {
        center: [f32; 2],
        size: [f32; 2],
    },
    Rectangle {
        center: [f32; 2],
        size: [f32; 2],
    },
    Path {
        points: Vec<[f32; 2]>,
        width: f32,
    },
    Text {
        at: [f32; 2],
        content: String,
        size: f32,
    },
}

impl Canvas2dDrawing {
    pub fn project(&self) -> Result<Vec<ProjectedCanvasItem>, String> {
        let min = [self.x[0], self.y[0]].map(f64::from);
        let max = [self.x[1], self.y[1]].map(f64::from);
        if !min.into_iter().chain(max).all(f64::is_finite) || max[0] <= min[0] || max[1] <= min[1] {
            return Err("画布 X 和 Y 范围必须是有限的递增区间".to_owned());
        }
        let scale = [
            f64::from(CANVAS_2D_SIZE[0]) / (max[0] - min[0]),
            f64::from(CANVAS_2D_SIZE[1]) / (max[1] - min[1]),
        ];
        let position = |[x, y]: [f32; 2]| {
            checked_pair([
                (f64::from(x) - min[0]) * scale[0],
                (max[1] - f64::from(y)) * scale[1],
            ])
        };
        let dimensions = |[x, y]: [f32; 2]| {
            let projected = checked_pair([f64::from(x) * scale[0], f64::from(y) * scale[1]])?;
            positive(projected[0])?;
            positive(projected[1])?;
            Ok::<_, &'static str>(projected)
        };
        let mut ids = HashSet::new();
        self.items
            .iter()
            .map(|item| {
                if item.id.trim().is_empty() || !ids.insert(item.id.as_str()) {
                    return Err(format!("画布图元 ID {:?} 必须非空且唯一", item.id));
                }
                let project = || {
                    let default_color = match item.geometry {
                        Canvas2dGeometry::Text { .. } => ArtifactColor::Text,
                        Canvas2dGeometry::Node { .. } => ArtifactColor::Surface,
                        _ => ArtifactColor::Lavender,
                    };
                    let color = ArtifactColor::resolve(item.color.as_deref(), default_color)?;
                    let make_path = |vertices: &[[f32; 2]], width| {
                    let mut points = vertices
                            .iter()
                            .copied()
                            .map(position)
                            .collect::<Result<Vec<_>, _>>()?;
                    points.dedup();
                    if points.len() < 2 {
                        return Err("路径至少需要两个不同的投影点");
                        }
                        Ok(ProjectedCanvasGeometry::Path {
                            points,
                            width: positive(width)?,
                        })
                    };
                    let geometry = match &item.geometry {
                        Canvas2dGeometry::Point { at, radius } => {
                            ProjectedCanvasGeometry::Ellipse {
                                center: position(*at)?,
                                radii: [positive(radius.unwrap_or(3.0))?; 2],
                            }
                        }
                        Canvas2dGeometry::Line { from, to, width } => {
                            make_path(&[*from, *to], width.unwrap_or(2.0))?
                        }
                        Canvas2dGeometry::Path { points, width } => {
                            make_path(points, width.unwrap_or(2.0))?
                        }
                        Canvas2dGeometry::Circle { center, radius } => {
                            ProjectedCanvasGeometry::Ellipse {
                                center: position(*center)?,
                                radii: dimensions([*radius; 2])?,
                            }
                        }
                        Canvas2dGeometry::Ellipse { center, radii } => {
                            ProjectedCanvasGeometry::Ellipse {
                                center: position(*center)?,
                                radii: dimensions(*radii)?,
                            }
                        }
                        Canvas2dGeometry::Node { center, size } => ProjectedCanvasGeometry::Node {
                            center: position(*center)?,
                            size: dimensions(*size)?,
                        },
                        Canvas2dGeometry::Rectangle { center, size } => {
                            ProjectedCanvasGeometry::Rectangle {
                                center: position(*center)?,
                                size: dimensions(*size)?,
                            }
                        }
                        Canvas2dGeometry::Text { at, content, size } => {
                            if content.trim().is_empty() {
                                return Err("文字图元不能为空");
                            }
                            if content.chars().any(|character| {
                                !matches!(character, '\n' | '\t' | '\r' | ' '..='\u{fffd}' | '\u{10000}'..='\u{10ffff}')
                            }) {
                                return Err("文字图元包含画布不支持的字符");
                            }
                            ProjectedCanvasGeometry::Text {
                                at: position(*at)?,
                                content: content.clone(),
                                size: positive(size.unwrap_or(14.0))?,
                            }
                        }
                    };
                    Ok(ProjectedCanvasItem {
                        id: item.id.clone(),
                        color,
                        geometry,
                    })
                };
                project().map_err(|reason| format!("画布图元 {:?}：{reason}", item.id))
            })
            .collect()
    }
}

fn checked_pair(values: [f64; 2]) -> Result<[f32; 2], &'static str> {
    let values = values.map(|value| value as f32);
    if !values.into_iter().all(|value| (value * value).is_finite()) {
        return Err("坐标或尺寸超出画布可投影范围");
    }
    Ok(values)
}

fn positive(value: f32) -> Result<f32, &'static str> {
    if value <= 0.0 || !(value * value).is_finite() {
        return Err("绘制尺寸必须是有限的正数");
    }
    Ok(value)
}
