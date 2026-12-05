use crate::{account::Agent, service};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    pub id: String,
    pub efforts: Vec<String>,
    pub fast: bool,
    capacity: ModelCapacity,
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

#[derive(Deserialize)]
struct Directory {
    models: Vec<Value>,
}

impl Agent {
    pub(crate) fn model_capacity(&self, id: &str) -> ModelCapacity {
        self.find_model_capacity(id).unwrap_or_else(|| {
            tracing::error!(model = id, "已选模型未出现在模型目录中");
            panic!("Model catalog has no context capacity for {id}");
        })
    }

    pub(crate) fn find_model_capacity(&self, id: &str) -> Option<ModelCapacity> {
        let catalog = self
            .model_catalog
            .lock()
            .unwrap_or_else(|_| panic!("Model catalog lock was poisoned"));
        catalog
            .iter()
            .find(|model| model.id == id)
            .map(|model| model.capacity)
    }

    pub(crate) async fn load_models(&self) -> Result<Vec<Model>, String> {
        let client = service::client()?;
        let directory: Directory = self
            .send_model_request(&(), async |_, credential, _| {
                let request = client
                    .get("https://chatgpt.com/backend-api/codex/models?client_version=0.171.0")
                    .timeout(Duration::from_secs(60));
                service::send(service::authorize(request, credential))
                    .await?
                    .json()
                    .await
                    .map_err(service::transport_error)
            })
            .await
            .map_err(service::request_error)?;
        let mut models = Vec::new();
        for item in directory.models {
            if item["visibility"] != "list"
                || item["allow_only_chatgpt_workspace_executor"] == true
                || item["allow_only_codex_cloud_agent_orchestrator"] == true
                || !item["input_modalities"]
                    .as_array()
                    .is_some_and(|values| values.iter().any(|v| v == "text"))
            {
                continue;
            }
            let Some(levels) = item["supported_reasoning_levels"]
                .as_array()
                .filter(|v| !v.is_empty())
            else {
                continue;
            };
            let id = item["slug"]
                .as_str()
                .filter(|id| !id.is_empty())
                .ok_or("模型目录中的可选模型缺少标识")?
                .to_owned();
            let efforts = levels
                .iter()
                .map(|level| {
                    level["effort"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .ok_or_else(|| format!("{id} 的推理档位缺少标识"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            let fast = match item["service_tiers"].as_array() {
                Some(tiers) => tiers
                    .iter()
                    .any(|tier| matches!(tier["id"].as_str(), Some("priority" | "fast"))),
                None => item["additional_speed_tiers"]
                    .as_array()
                    .is_some_and(|tiers| tiers.iter().any(|tier| tier == "fast")),
            };
            let capacity = ModelCapacity::from_catalog(&id, item);
            tracing::debug!(%id, ?efforts, fast, ?capacity, "已读取可选模型");
            models.push(Model {
                id,
                efforts,
                fast,
                capacity,
            });
        }
        if models.is_empty() {
            return Err("当前账号没有具备推理档位的可选文本模型".into());
        }
        *self
            .model_catalog
            .lock()
            .unwrap_or_else(|_| panic!("Model catalog lock was poisoned")) = models.clone();
        Ok(models)
    }
}
