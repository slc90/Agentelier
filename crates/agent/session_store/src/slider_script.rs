use rhai::{AST, Dynamic, Engine, Map, Scope};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SliderInput {
    #[schemars(
        description = "Non-blank label displayed next to the current value.",
        length(min = 1)
    )]
    pub label: String,
    #[schemars(description = "Inclusive lower bound, representable by the control.")]
    pub min: f64,
    #[schemars(
        description = "Inclusive upper bound. The range must be finite and strictly increasing in control precision."
    )]
    pub max: f64,
    #[schemars(description = "Finite positive increment from either endpoint.", extend("exclusiveMinimum" = 0))]
    pub step: f64,
    #[schemars(
        description = "One of the endpoints or a value in range reachable by applying step from either endpoint."
    )]
    pub initial: f64,
}

impl SliderInput {
    pub fn validate(&self) -> Result<(), SliderScriptError> {
        if self.label.trim().is_empty() {
            return Err(SliderScriptError::Parameter("label 不能为空"));
        }
        let min = self.min as f32;
        let max = self.max as f32;
        if !min.is_finite() || !max.is_finite() || min >= max || !(max - min).is_finite() {
            return Err(SliderScriptError::Parameter(
                "min 和 max 必须构成有限的递增范围",
            ));
        }
        let step = self.step as f32;
        if !step.is_finite() || step <= 0.0 {
            return Err(SliderScriptError::Parameter("step 必须是有效的正数"));
        }
        if !self.contains(self.initial) {
            return Err(SliderScriptError::Parameter(
                "initial 必须是范围内可按步长选取的值",
            ));
        }
        Ok(())
    }

    pub fn contains(&self, value: f64) -> bool {
        if !(self.min..=self.max).contains(&value) {
            return false;
        }
        let snapped = self.nearest(value);
        let rounding = f64::EPSILON * 4.0 * value.abs().max(snapped.abs()).max(self.step);
        (value - snapped).abs() <= rounding.min(self.step / 1024.0)
    }

    pub fn nearest(&self, value: f64) -> f64 {
        nearest_grid_value(value, self.min, self.max, self.step)
    }

    pub fn widget_value(&self, value: f64) -> f32 {
        nearest_grid_value(
            f64::from(value as f32),
            f64::from(self.min as f32),
            f64::from(self.max as f32),
            f64::from(self.step as f32),
        ) as f32
    }

    pub fn selection_from_widget(&self, value: f32) -> f64 {
        if value == self.min as f32 {
            return self.min;
        }
        if value == self.max as f32 {
            return self.max;
        }
        let parse = |display: String| {
            display.parse::<f64>().unwrap_or_else(|error| {
                panic!("Could not parse formatted slider input {display}: {error}")
            })
        };
        let decimal = parse(value.to_string());
        if self.contains(decimal) {
            return decimal;
        }
        // Widgetry calculates with f32 bounds. Recover the decimal grid of the saved definition.
        let nearest = self.nearest(f64::from(value));
        let places = [self.min, self.max, self.step]
            .into_iter()
            .map(|number| {
                number
                    .to_string()
                    .split_once('.')
                    .map_or(0, |(_, scale)| scale.len())
            })
            .max()
            .unwrap_or_default();
        let rounded = parse(format!("{nearest:.places$}"));
        if self.contains(rounded) {
            rounded
        } else {
            nearest
        }
    }
}

fn nearest_grid_value(value: f64, min: f64, max: f64, step: f64) -> f64 {
    let from_min = (min + ((value - min) / step).round() * step).clamp(min, max);
    let from_max = (max - ((max - value) / step).round() * step).clamp(min, max);
    if (value - from_min).abs() <= (value - from_max).abs() {
        from_min
    } else {
        from_max
    }
}

#[derive(Debug)]
pub enum SliderScriptError {
    Parameter(&'static str),
    Syntax(rhai::ParseError),
    Evaluation(Box<rhai::EvalAltResult>),
    Output(String),
}

impl fmt::Display for SliderScriptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parameter(reason) => write!(f, "滑块参数错误：{reason}"),
            Self::Syntax(error) => write!(f, "Rhai 语法错误：{error}"),
            Self::Evaluation(error) => write!(f, "Rhai 求值失败：{error}"),
            Self::Output(actual) => write!(f, "Rhai 脚本须返回普通字符串，实际得到 {actual}"),
        }
    }
}

impl std::error::Error for SliderScriptError {}

pub struct SliderScript {
    input: SliderInput,
    engine: Engine,
    ast: AST,
}

impl SliderScript {
    pub fn input(&self) -> &SliderInput {
        &self.input
    }

    pub fn compile(input: SliderInput, source: &str) -> Result<Self, SliderScriptError> {
        input.validate()?;
        let mut engine = Engine::new();
        let max_operations_per_input = 100_000;
        let max_result_bytes = 16_384;
        engine
            .set_max_operations(max_operations_per_input)
            .set_max_string_size(max_result_bytes);
        let ast = engine.compile(source).map_err(SliderScriptError::Syntax)?;
        Ok(Self { input, engine, ast })
    }

    pub fn initial(&self) -> Result<String, SliderScriptError> {
        self.evaluate(self.input.initial)
    }

    pub fn evaluate(&self, value: f64) -> Result<String, SliderScriptError> {
        if !self.input.contains(value) {
            return Err(SliderScriptError::Parameter(
                "value 必须是范围内可按步长选取的值",
            ));
        }
        let params = Map::from_iter([
            ("label".into(), Dynamic::from(self.input.label.clone())),
            ("min".into(), Dynamic::from(self.input.min)),
            ("max".into(), Dynamic::from(self.input.max)),
            ("step".into(), Dynamic::from(self.input.step)),
            ("initial".into(), Dynamic::from(self.input.initial)),
        ]);
        let mut scope = Scope::new();
        scope
            .push_constant("value", value)
            .push_constant("params", params);
        let output = self
            .engine
            .eval_ast_with_scope::<Dynamic>(&mut scope, &self.ast)
            .map_err(SliderScriptError::Evaluation)?;
        output
            .into_string()
            .map_err(|name| SliderScriptError::Output(name.into()))
    }
}
