use super::{
    DrawingKind, ReplyArtifactDrawings, ReplyArtifactParameter, drawings::DrawingPositions,
};
use rhai::{AST, Dynamic, Engine, EvalAltResult, ImmutableString, Map, Scope};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub type ReplyArtifactValues = BTreeMap<String, ReplyArtifactValue>;

pub struct ReplyArtifactOutput {
    pub values: ReplyArtifactValues,
    pub drawings: ReplyArtifactDrawings,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(untagged)]
pub enum ReplyArtifactValue {
    Flag(bool),
    Number(f64),
    Text(String),
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplyArtifactInteraction {
    Drag,
    Number,
    Selection,
    Toggle,
    Text,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReplyArtifactEvent {
    Mount,
    Restore {
        elapsed_ms: Option<u64>,
    },
    Revise {
        elapsed_ms: Option<u64>,
    },
    Click {
        source: String,
    },
    Key {
        source: String,
        key: String,
    },
    Change {
        source: String,
        interaction: ReplyArtifactInteraction,
        parameter: String,
        value: ReplyArtifactValue,
    },
    Submit {
        source: String,
        parameter: String,
        value: String,
    },
    Play {
        source: String,
        elapsed_ms: u64,
    },
    Pause {
        source: String,
        elapsed_ms: u64,
    },
    Reset {
        source: String,
        elapsed_ms: u64,
    },
    Tick {
        elapsed_ms: u64,
        delta_ms: u32,
    },
}

impl ReplyArtifactEvent {
    pub fn changed_parameter(&self) -> Option<&str> {
        match self {
            Self::Change { parameter, .. } => Some(parameter),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReplyButtonRole {
    #[default]
    Primary,
    Secondary,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReplyButtonCommand {
    #[default]
    Click,
    Play,
    Pause,
    Reset,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReplyPlaybackSpec {
    #[schemars(range(min = 1))]
    pub period_ms: u32,
    #[serde(default)]
    pub play_after_reset: bool,
}

pub struct ReplyArtifactScript {
    engine: Engine,
    ast: AST,
    parameters: BTreeMap<String, ReplyArtifactParameter>,
    canvases: BTreeMap<String, DrawingKind>,
}

impl ReplyArtifactScript {
    pub(super) fn compile(
        source: &str,
        parameters: BTreeMap<String, ReplyArtifactParameter>,
        images: BTreeMap<String, (u32, u32)>,
        canvases: BTreeMap<String, DrawingKind>,
    ) -> Result<Self, String> {
        let mut engine = Engine::new();
        let operation_limit = 100_000;
        let string_limit = 16_384;
        engine
            .set_max_operations(operation_limit)
            .set_max_string_size(string_limit);
        engine.register_fn("image_size", move |source: ImmutableString| {
            let (width, height) = images.get(source.as_str()).ok_or_else(|| {
                Box::<EvalAltResult>::from(format!("此产物没有声明会话图片 {source}"))
            })?;
            Ok::<_, Box<EvalAltResult>>(Map::from_iter([
                ("width".into(), Dynamic::from_int(i64::from(*width))),
                ("height".into(), Dynamic::from_int(i64::from(*height))),
            ]))
        });
        let ast = engine
            .compile(source)
            .map_err(|error| format!("Rhai 语法错误：{error}"))?;
        let ast = if canvases.is_empty() {
            ast
        } else {
            // Compile the nested drawing literals separately so user scripts retain the engine limits.
            static HELPERS: std::sync::LazyLock<AST> = std::sync::LazyLock::new(|| {
                let builtin_depth = 64;
                Engine::new()
                    .set_max_expr_depths(builtin_depth, builtin_depth)
                    .compile(include_str!("canvas.rhai"))
                    .unwrap_or_else(|error| panic!("Invalid built-in canvas functions: {error}"))
            });
            HELPERS.merge(&ast)
        };
        Ok(Self {
            engine,
            ast,
            parameters,
            canvases,
        })
    }

    pub fn run(
        &self,
        accepted: &ReplyArtifactValues,
        accepted_drawings: &ReplyArtifactDrawings,
        event: &ReplyArtifactEvent,
        elapsed_if_missing: Option<u64>,
    ) -> Result<ReplyArtifactOutput, String> {
        let mut proposed = accepted.clone();
        if let ReplyArtifactEvent::Change {
            parameter, value, ..
        } = event
        {
            self.validate(parameter, value)?;
            proposed.insert(parameter.clone(), value.clone());
        }
        self.evaluate(
            accepted,
            proposed,
            accepted_drawings,
            event,
            elapsed_if_missing,
        )
    }

    pub(super) fn evaluate(
        &self,
        accepted: &ReplyArtifactValues,
        mut proposed: ReplyArtifactValues,
        accepted_drawings: &ReplyArtifactDrawings,
        event: &ReplyArtifactEvent,
        elapsed_if_missing: Option<u64>,
    ) -> Result<ReplyArtifactOutput, String> {
        let convert = |value| rhai::serde::to_dynamic(value).map_err(|error| error.to_string());
        let mut event = rhai::serde::to_dynamic(event)
            .map_err(|error| error.to_string())?
            .try_cast::<Map>()
            .ok_or("无法构建 Rhai 交互事件")?;
        if let Some(elapsed_ms) = elapsed_if_missing
            && !event.contains_key("elapsed_ms")
        {
            event.insert(
                "elapsed_ms".into(),
                rhai::serde::to_dynamic(elapsed_ms).map_err(|error| error.to_string())?,
            );
        }
        let mut scope = Scope::new();
        scope
            .push_constant("event", event)
            .push_constant("state", convert(accepted)?)
            .push("params", convert(&proposed)?);
        if !self.canvases.is_empty() {
            let theme = Map::from_iter(
                super::ArtifactColor::ROLES.map(|(name, _)| (name.into(), Dynamic::from(name))),
            );
            scope
                .push("theme", theme)
                .push("drawings", Map::new())
                .push("drawing_positions", Map::new());
        }
        let output = self
            .engine
            .eval_ast_with_scope::<Dynamic>(&mut scope, &self.ast)
            .map_err(|error| format!("Rhai 计算失败：{error}"))?;
        let patch: ReplyArtifactValues = rhai::serde::from_dynamic(&output)
            .map_err(|error| format!("Rhai 必须返回参数映射：{error}"))?;
        for (name, value) in patch {
            self.validate(&name, &value)?;
            proposed.insert(name, value);
        }
        let mut drawings = ReplyArtifactDrawings::new();
        if !self.canvases.is_empty() {
            let output = scope
                .get_value::<Dynamic>("drawings")
                .ok_or("Rhai drawings 必须保留为画布批次的映射")?;
            drawings = rhai::serde::from_dynamic(&output)
                .map_err(|error| format!("Rhai drawings 必须是有效画布批次的映射：{error}"))?;
            let updates = scope
                .get_value::<Dynamic>("drawing_positions")
                .ok_or("Rhai drawing_positions 必须保留为图元位置更新的映射")?;
            let positions: DrawingPositions =
                rhai::serde::from_dynamic(&updates).map_err(|error| {
                    format!("Rhai drawing_positions 必须是有效的图元位置更新映射：{error}")
                })?;
            for (id, updates) in positions {
                if !self.canvases.contains_key(&id) {
                    return Err(format!("Rhai 返回了未声明的画布 {id:?}"));
                }
                if drawings.contains_key(&id) {
                    return Err(format!(
                        "画布 {id:?} 在同一事件中同时收到了完整批次和位置更新"
                    ));
                }
                let previous = accepted_drawings
                    .get(&id)
                    .ok_or_else(|| format!("画布 {id:?} 必须有完整批次才能更新图元位置"))?;
                if !updates.is_empty() {
                    let mut drawing = previous.clone();
                    drawing
                        .move_items(updates)
                        .map_err(|error| format!("画布 {id:?}：{error}"))?;
                    drawings.insert(id, drawing);
                }
            }
            for (id, drawing) in &drawings {
                let Some(kind) = self.canvases.get(id).copied() else {
                    return Err(format!("Rhai 返回了未声明的画布 {id:?}"));
                };
                if kind != drawing.kind() {
                    return Err(format!("画布 {id:?} 的批次类型与定义不一致"));
                }
                drawing
                    .validate()
                    .map_err(|error| format!("画布 {id:?}：{error}"))?;
            }
        }
        Ok(ReplyArtifactOutput {
            values: proposed,
            drawings,
        })
    }

    fn validate(&self, name: &str, value: &ReplyArtifactValue) -> Result<(), String> {
        let Some(parameter) = self.parameters.get(name) else {
            return Err(format!("Rhai 返回了未定义的参数 {name:?}"));
        };
        if !parameter.accepts(value) {
            return Err(format!("Rhai 参数 {name:?} 不符合当前类型、范围或取值约束"));
        }
        Ok(())
    }
}
