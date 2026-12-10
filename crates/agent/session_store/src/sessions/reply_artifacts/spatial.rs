use super::preview_color;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Canvas3dView {
    pub target: [f32; 3],
    pub yaw_degrees: f32,
    pub pitch_degrees: f32,
    pub distance: f32,
}

impl Canvas3dView {
    pub fn validate(self) -> Result<(), &'static str> {
        position(self.target)?;
        if !self.yaw_degrees.is_finite()
            || !self.pitch_degrees.is_finite()
            || self.pitch_degrees <= -90.0
            || self.pitch_degrees >= 90.0
        {
            return Err("视角方位必须有限，俯仰必须在 -90° 和 90° 之间");
        }
        positive(self.distance, "视角距离必须是有限的正数")?;
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Canvas3dDrawing {
    pub items: Vec<Canvas3dItem>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Canvas3dItem {
    pub id: String,
    #[schemars(description = "Geometry color in #RRGGBB format.")]
    pub color: String,
    pub geometry: Canvas3dGeometry,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Canvas3dGeometry {
    Point {
        at: [f32; 3],
        radius: Option<f32>,
    },
    Line {
        from: [f32; 3],
        to: [f32; 3],
        radius: Option<f32>,
    },
    Path {
        points: Vec<[f32; 3]>,
        radius: Option<f32>,
    },
    Arrow {
        from: [f32; 3],
        to: [f32; 3],
        radius: Option<f32>,
        head_length: Option<f32>,
        head_radius: Option<f32>,
    },
}

pub struct ProjectedSpatialItem {
    pub id: String,
    pub color: [u8; 3],
    pub geometry: ProjectedSpatialGeometry,
}

pub enum ProjectedSpatialGeometry {
    Point {
        at: [f32; 3],
        radius: f32,
    },
    Path {
        points: Vec<[f32; 3]>,
        radius: f32,
    },
    Arrow {
        from: [f32; 3],
        to: [f32; 3],
        radius: f32,
        head_length: f32,
        head_radius: f32,
    },
}

impl Canvas3dDrawing {
    pub fn project(&self) -> Result<Vec<ProjectedSpatialItem>, String> {
        let mut ids = HashSet::new();
        self.items
            .iter()
            .map(|item| {
                if item.id.trim().is_empty() || !ids.insert(item.id.as_str()) {
                    return Err(format!("空间图元 ID {:?} 必须非空且唯一", item.id));
                }
                let color = preview_color(&item.color)
                    .map_err(|reason| format!("空间图元 {:?}：{reason}", item.id))?;
                let geometry = item
                    .geometry
                    .project()
                    .map_err(|reason| format!("空间图元 {:?}：{reason}", item.id))?;
                Ok(ProjectedSpatialItem {
                    id: item.id.clone(),
                    color,
                    geometry,
                })
            })
            .collect()
    }
}

impl Canvas3dGeometry {
    fn project(&self) -> Result<ProjectedSpatialGeometry, &'static str> {
        let radius_value = |value| positive(value, "空间图元半径必须是有限的正数");
        let path = |mut points: Vec<[f32; 3]>, radius| {
            points.dedup();
            if points.len() < 2 {
                return Err("空间线段或折线至少需要两个不同的点");
            }
            for pair in points.windows(2) {
                segment_length(pair[0], pair[1])?;
            }
            Ok(ProjectedSpatialGeometry::Path {
                points,
                radius: radius_value(radius)?,
            })
        };
        match self {
            Self::Point { at, radius } => Ok(ProjectedSpatialGeometry::Point {
                at: position(*at)?,
                radius: radius_value(radius.unwrap_or(0.1))?,
            }),
            Self::Line { from, to, radius } => path(vec![*from, *to], radius.unwrap_or(0.035)),
            Self::Path { points, radius } => path(points.clone(), radius.unwrap_or(0.035)),
            Self::Arrow {
                from,
                to,
                radius,
                head_length,
                head_radius,
            } => {
                let length = segment_length(*from, *to)?;
                let radius = radius_value(radius.unwrap_or(0.045))?;
                let head_length = positive(
                    head_length.unwrap_or(length * 0.25),
                    "箭头头部长必须是有限的正数",
                )?;
                if head_length >= length {
                    return Err("箭头头部长必须小于箭头总长度");
                }
                Ok(ProjectedSpatialGeometry::Arrow {
                    from: *from,
                    to: *to,
                    radius,
                    head_length,
                    head_radius: radius_value(head_radius.unwrap_or(radius * 2.6))?,
                })
            }
        }
    }
}

fn position(point: [f32; 3]) -> Result<[f32; 3], &'static str> {
    if !point
        .iter()
        .all(|coordinate| (coordinate * coordinate).is_finite())
    {
        return Err("空间坐标必须在可绘制的有限范围内");
    }
    Ok(point)
}

fn segment_length(from: [f32; 3], to: [f32; 3]) -> Result<f32, &'static str> {
    let [x, y, z] = position(from)?;
    let [a, b, c] = position(to)?;
    let [dx, dy, dz] = [a - x, b - y, c - z];
    let squared = dx.mul_add(dx, dy.mul_add(dy, dz * dz));
    if !squared.is_finite() || squared <= 0.0 {
        return Err("空间线段的起终点必须不同且间距可计算");
    }
    Ok(squared.sqrt())
}

fn positive(value: f32, error: &'static str) -> Result<f32, &'static str> {
    if value <= 0.0 || !(value * value).is_finite() {
        return Err(error);
    }
    Ok(value)
}
