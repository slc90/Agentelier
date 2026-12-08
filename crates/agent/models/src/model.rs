use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    pub id: String,
    pub efforts: Vec<String>,
    pub fast: bool,
    image_input: bool,
    capacity: ModelCapacity,
    multi_agent_reasoning_effort: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelCapacity {
    pub window: u64,
    pub effective: u64,
    pub auto_compact: u64,
}

#[derive(Deserialize)]
struct ContextWindow {
    context_window: Option<u64>,
    max_context_window: Option<u64>,
    #[serde(default = "default_effective_percent")]
    effective_context_window_percent: u8,
    auto_compact_token_limit: Option<u64>,
}

const fn default_effective_percent() -> u8 {
    95
}

impl ModelCapacity {
    fn from_catalog(id: &str, record: Value) -> Self {
        let capacity = serde_json::from_value::<ContextWindow>(record)
            .map_err(|error| error.to_string())
            .and_then(ContextWindow::resolve);
        capacity.unwrap_or_else(|reason| {
            tracing::error!(model = id, %reason, "模型的上下文容量无效");
            panic!("Invalid context capacity for {id}: {reason}");
        })
    }
}

impl ContextWindow {
    fn resolve(self) -> Result<ModelCapacity, String> {
        let window = self
            .context_window
            .or(self.max_context_window)
            .filter(|&size| size > 0)
            .ok_or("缺少正数上下文窗口")?;
        let effective_percent = self.effective_context_window_percent;
        const WHOLE_PERCENT: u8 = 100;
        const DEFAULT_COMPACTION_PERCENT: u8 = 90;
        if !(1..=WHOLE_PERCENT).contains(&effective_percent) {
            return Err(format!("无效的上下文有效比例 {effective_percent}"));
        }
        let percent_of_window = |percent| {
            let fraction = u128::from(window) * u128::from(percent) / u128::from(WHOLE_PERCENT);
            u64::try_from(fraction).unwrap_or_else(|_| panic!("Context window percentage overflow"))
        };
        let effective = percent_of_window(effective_percent);
        let default_limit = percent_of_window(DEFAULT_COMPACTION_PERCENT);
        let auto_compact = self
            .auto_compact_token_limit
            .unwrap_or(default_limit)
            .min(default_limit);
        if effective == 0 || auto_compact == 0 {
            return Err("有效容量或自动压缩阈值为零".to_owned());
        }
        Ok(ModelCapacity {
            window,
            effective,
            auto_compact,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelSelection {
    pub model: String,
    pub effort: String,
    pub fast: bool,
}

pub enum ModelEdit<'a> {
    Model(&'a str),
    Effort(&'a str),
    Fast(bool),
}

impl ModelSelection {
    pub fn initial(models: &[Model]) -> Self {
        let model = models
            .iter()
            .find(|model| model.id == "gpt-6.2-sol")
            .or_else(|| models.first())
            .unwrap_or_else(|| panic!("Ready directory contains no models"));
        model.selection(None)
    }

    pub fn edited(&self, models: &[Model], edit: ModelEdit<'_>) -> Option<Self> {
        let id = match edit {
            ModelEdit::Model(id) => id,
            _ => &self.model,
        };
        let model = models.iter().find(|model| model.id == id)?;
        match edit {
            ModelEdit::Model(_) => Some(model.selection(Some(self))),
            ModelEdit::Effort(effort) if model.efforts.iter().any(|value| value == effort) => {
                Some(Self {
                    effort: effort.to_owned(),
                    ..self.clone()
                })
            }
            ModelEdit::Fast(fast) if model.fast => Some(Self {
                fast,
                ..self.clone()
            }),
            _ => None,
        }
    }
}

impl Model {
    pub fn from_catalog(id: String, efforts: Vec<String>, fast: bool, record: Value) -> Self {
        let image_input = record["input_modalities"]
            .as_array()
            .is_some_and(|values| values.iter().any(|value| value == "image"));
        let multi_agent_reasoning_effort = record["multi_agent_reasoning_effort"]
            .as_str()
            .map(str::to_owned);
        let capacity = ModelCapacity::from_catalog(&id, record);
        Self {
            id,
            efforts,
            fast,
            image_input,
            capacity,
            multi_agent_reasoning_effort,
        }
    }

    pub fn capacity(&self) -> ModelCapacity {
        self.capacity
    }

    pub fn supports_image_input(&self) -> bool {
        self.image_input
    }

    pub fn ultra_inference_effort(&self) -> &str {
        if let Some(effort) = self.multi_agent_reasoning_effort.as_deref()
            && effort != "ultra"
            && self.efforts.iter().any(|supported| supported == effort)
        {
            return effort;
        }
        if self.efforts.iter().any(|effort| effort == "max") {
            return "max";
        }
        self.efforts
            .iter()
            .rfind(|effort| *effort != "ultra")
            .map_or("medium", String::as_str)
    }

    fn selection(&self, previous: Option<&ModelSelection>) -> ModelSelection {
        let effort = previous
            .and_then(|previous| {
                self.efforts
                    .iter()
                    .find(|effort| **effort == previous.effort)
            })
            .or_else(|| self.efforts.iter().find(|effort| *effort == "high"))
            .or_else(|| self.efforts.first())
            .unwrap_or_else(|| panic!("Selectable model {} contains no reasoning levels", self.id));
        ModelSelection {
            model: self.id.clone(),
            effort: effort.clone(),
            fast: self.fast && previous.is_some_and(|selection| selection.fast),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResponseUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
    #[serde(default)]
    pub includes_reasoning: bool,
}
