use crate::WindowIdentity;
use serde::Deserialize;
use uuid::Uuid;

#[derive(Deserialize)]
#[cfg_attr(feature = "brp", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Shape {
    Rect([i32; 4]),
    Circle([i32; 3]),
    Arrow([i32; 4]),
    Highlight([i32; 4]),
    Line(Vec<[i32; 2]>),
    Text { at: [i32; 2], value: String },
    Spotlight([i32; 4]),
    Ripple([i32; 2]),
}

#[derive(Clone, Copy, Deserialize)]
#[cfg_attr(feature = "brp", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Ink {
    Rose,
    Mint,
    Violet,
    Gold,
    Blue,
}

pub struct Mark {
    pub shape: Shape,
    pub color: Option<Ink>,
    pub ms: Option<u32>,
    pub window: Option<WindowIdentity>,
    pub part: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Source {
    pub session: Uuid,
    pub turn: Uuid,
}

#[derive(Clone, Copy)]
pub enum DoodleCue {
    Drawing,
    Expectant,
}
