use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const GPT_6_3_ASTRA: &str = "gpt-6.3-astra";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    pub id: String,
    pub efforts: Vec<String>,
    pub fast: bool,
    image_input: bool,
    pub persistent: PersistentSettings,
    capacity: ModelCapacity,
    multi_agent_reasoning_effort: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelCapacity {
    pub window: u64,
    pub effective: u64,
    pub auto_compact: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct PersistentSettings {
    #[serde(rename = "persistent_instructions")]
    pub instructions: Option<String>,
    #[serde(rename = "persistent_turn_budget")]
    pub budget: Option<PersistentBudget>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct PersistentBudget {
    pub instructions: String,
    pub deadline_template: String,
    pub budget_seconds: u32,
    pub refresh_interval_seconds: Option<u32>,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatChannel {
    Codex,
    Api,
}

impl ChatChannel {
    pub fn supports(self, selection: &ModelSelection) -> bool {
        self.supports_effort(&selection.effort)
    }

    pub fn supports_effort(self, effort: &str) -> bool {
        self == Self::Codex || !matches!(effort, "ultra" | "persistent")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelSelection {
    pub model: String,
    pub effort: String,
    pub fast: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent: Option<SubagentSelection>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentSelection {
    pub model: String,
    pub effort: String,
}

pub enum ModelEdit<'a> {
    Model(&'a str),
    Effort(&'a str),
    Fast(bool),
    SubagentModel(&'a str),
    SubagentEffort(&'a str),
}

impl ModelSelection {
    pub fn is_persistent(&self) -> bool {
        self.effort == "persistent"
    }

    pub fn can_edit_subagent(&self) -> bool {
        self.effort == "ultra"
    }

    pub fn allows_proactive_delegation(&self) -> bool {
        self.is_persistent() || self.can_edit_subagent()
    }

    pub fn supports_audio_input(&self) -> bool {
        self.model == GPT_6_3_ASTRA
    }

    pub fn initial(models: &[Model], saved: Option<&Self>) -> Self {
        let [model] = models else {
            panic!("Expected one selectable chat model, got {}", models.len());
        };
        model.selection(saved)
    }

    pub fn edited(&self, models: &[Model], edit: ModelEdit<'_>) -> Option<Self> {
        if matches!(
            edit,
            ModelEdit::SubagentModel(_) | ModelEdit::SubagentEffort(_)
        ) {
            let current = self.subagent_selection(models)?;
            let subagent = match edit {
                ModelEdit::SubagentModel(id) => {
                    let model = models.iter().find(|model| model.id == id)?;
                    let effort = model
                        .subagent_efforts()
                        .find(|effort| *effort == current.effort)
                        .or_else(|| model.default_subagent_effort())?;
                    SubagentSelection {
                        model: id.to_owned(),
                        effort: effort.to_owned(),
                    }
                }
                ModelEdit::SubagentEffort(effort)
                    if models.iter().any(|model| {
                        model.id == current.model
                            && model.subagent_efforts().any(|value| value == effort)
                    }) =>
                {
                    SubagentSelection {
                        effort: effort.to_owned(),
                        ..current.clone()
                    }
                }
                _ => return None,
            };
            return (subagent != current).then(|| Self {
                subagent: Some(subagent),
                ..self.clone()
            });
        }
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

    pub fn subagent_selection(&self, models: &[Model]) -> Option<SubagentSelection> {
        if !self.can_edit_subagent() {
            return None;
        }
        if let Some(selection) = &self.subagent {
            return Some(selection.clone());
        }
        let model = models.iter().find(|model| model.id == self.model)?;
        Some(SubagentSelection {
            model: model.id.clone(),
            effort: model.default_subagent_effort()?.to_owned(),
        })
    }
}

impl Model {
    pub fn from_catalog(id: String, efforts: Vec<String>, fast: bool, mut record: Value) -> Self {
        let image_input = record["input_modalities"]
            .as_array()
            .is_some_and(|values| values.iter().any(|value| value == "image"));
        let multi_agent_reasoning_effort = record["multi_agent_reasoning_effort"]
            .as_str()
            .map(str::to_owned);
        let persistent =
            serde_json::from_value::<Option<PersistentSettings>>(record["model_messages"].take())
                .unwrap_or_else(|error| panic!("Invalid Persistent settings for {id}: {error}"))
                .unwrap_or_default();
        let capacity = ModelCapacity::from_catalog(&id, record);
        Self {
            id,
            efforts,
            fast,
            image_input,
            persistent,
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
        if self.subagent_efforts().any(|effort| effort == "max") {
            return "max";
        }
        self.default_subagent_effort().unwrap_or("medium")
    }

    pub fn subagent_efforts(&self) -> impl DoubleEndedIterator<Item = &str> + Clone {
        self.efforts
            .iter()
            .map(String::as_str)
            .filter(|effort| *effort != "ultra")
    }

    fn default_subagent_effort(&self) -> Option<&str> {
        if let Some(effort) = self.multi_agent_reasoning_effort.as_deref()
            && self.subagent_efforts().any(|supported| supported == effort)
        {
            return Some(effort);
        }
        self.subagent_efforts()
            .find(|effort| *effort == "max")
            .or_else(|| self.subagent_efforts().next_back())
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
            subagent: previous
                .and_then(|selection| selection.subagent.as_ref())
                .filter(|child| {
                    child.model == self.id
                        && self.subagent_efforts().any(|effort| effort == child.effort)
                })
                .cloned(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResponseUsage {
    pub input_tokens: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cached_input_tokens: Option<u64>,
    pub output_tokens: u64,
    pub total_tokens: u64,
    #[serde(default)]
    pub includes_reasoning: bool,
}
