use super::ReplyArtifactParameter;
use rhai::{AST, Dynamic, Engine, EvalAltResult, ImmutableString, Map, Scope};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub type ReplyArtifactValues = BTreeMap<String, ReplyArtifactValue>;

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
}

impl ReplyArtifactScript {
    pub(super) fn compile(
        source: &str,
        parameters: BTreeMap<String, ReplyArtifactParameter>,
        images: BTreeMap<String, (u32, u32)>,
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
        Ok(Self {
            engine,
            ast,
            parameters,
        })
    }

    pub fn run(
        &self,
        accepted: &ReplyArtifactValues,
        event: &ReplyArtifactEvent,
    ) -> Result<ReplyArtifactValues, String> {
        let mut proposed = accepted.clone();
        if let ReplyArtifactEvent::Change {
            parameter, value, ..
        } = event
        {
            self.validate(parameter, value)?;
            proposed.insert(parameter.clone(), value.clone());
        }
        let convert = |value| rhai::serde::to_dynamic(value).map_err(|error| error.to_string());
        let mut scope = Scope::new();
        scope
            .push_constant(
                "event",
                rhai::serde::to_dynamic(event).map_err(|error| error.to_string())?,
            )
            .push_constant("state", convert(accepted)?)
            .push("params", convert(&proposed)?);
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
        Ok(proposed)
    }

    fn validate(&self, name: &str, value: &ReplyArtifactValue) -> Result<(), String> {
        let Some(parameter) = self.parameters.get(name) else {
            return Err(format!("Rhai 返回了未定义的参数 {name:?}"));
        };
        let valid = match (parameter, value) {
            (ReplyArtifactParameter::Number { input }, ReplyArtifactValue::Number(value)) => {
                input.contains(*value)
            }
            (ReplyArtifactParameter::Choice { options, .. }, ReplyArtifactValue::Text(value)) => {
                options.iter().any(|option| option.value == *value)
            }
            (ReplyArtifactParameter::Boolean { .. }, ReplyArtifactValue::Flag(_)) => true,
            (ReplyArtifactParameter::Text { .. }, ReplyArtifactValue::Text(value)) => {
                !value.contains(['\r', '\n'])
            }
            _ => false,
        };
        if !valid {
            return Err(format!("Rhai 参数 {name:?} 不符合当前类型、范围或取值约束"));
        }
        Ok(())
    }
}
