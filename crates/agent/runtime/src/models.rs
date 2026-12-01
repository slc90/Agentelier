use crate::{account::Agent, service};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    pub id: String,
    pub efforts: Vec<String>,
    pub fast: bool,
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
            tracing::debug!(%id, ?efforts, fast, "已读取可选模型");
            models.push(Model { id, efforts, fast });
        }
        if models.is_empty() {
            return Err("当前账号没有具备推理档位的可选文本模型".into());
        }
        Ok(models)
    }
}
