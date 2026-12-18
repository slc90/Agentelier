use crate::{client::CodexClient, service};
use agentelier_agent_models::{
    GPT_6_3_ASTRA, Model, ModelCapacity, ModelSelection, PersistentSettings,
};
use serde::Deserialize;
use serde_json::Value;
use std::time::Duration;

#[derive(Deserialize)]
struct Directory {
    models: Vec<Value>,
}

impl CodexClient {
    pub fn delegated_selection(&self, parent: &ModelSelection) -> ModelSelection {
        if !parent.allows_proactive_delegation() {
            return ModelSelection {
                subagent: None,
                ..parent.clone()
            };
        }
        let catalog = self
            .model_catalog
            .lock()
            .unwrap_or_else(|_| panic!("Model catalog lock was poisoned"));
        let child = parent.subagent_selection(&catalog).unwrap_or_else(|| {
            panic!(
                "Model {} at effort {} has no subagent selection",
                parent.model, parent.effort
            )
        });
        let fast = parent.fast
            && catalog
                .iter()
                .any(|model| model.id == child.model && model.fast);
        ModelSelection {
            model: child.model,
            effort: child.effort,
            fast,
            subagent: None,
        }
    }

    pub(crate) fn inference_effort(&self, selection: &ModelSelection) -> String {
        // Codex expects the wire effort "disabled" for the local Persistent preset.
        if selection.effort == "persistent" {
            return "disabled".to_owned();
        }
        if selection.effort != "ultra" {
            return selection.effort.clone();
        }
        let catalog = self
            .model_catalog
            .lock()
            .unwrap_or_else(|_| panic!("Model catalog lock was poisoned"));
        let model = catalog
            .iter()
            .find(|model| model.id == selection.model)
            .unwrap_or_else(|| {
                panic!(
                    "Selected Ultra model {} is missing from the catalog",
                    selection.model
                )
            });
        let effort = model.ultra_inference_effort();
        tracing::debug!(model = %selection.model, selected_effort = %selection.effort, inference_effort = effort, "已解析 Ultra 的推理请求档位");
        effort.to_owned()
    }

    pub fn model_capacity(&self, id: &str) -> ModelCapacity {
        self.find_model_capacity(id).unwrap_or_else(|| {
            tracing::error!(model = id, "已选模型未出现在模型目录中");
            panic!("Model catalog has no context capacity for {id}");
        })
    }

    pub fn find_model_capacity(&self, id: &str) -> Option<ModelCapacity> {
        let catalog = self
            .model_catalog
            .lock()
            .unwrap_or_else(|_| panic!("Model catalog lock was poisoned"));
        catalog
            .iter()
            .find(|model| model.id == id)
            .map(Model::capacity)
    }

    pub fn persistent_settings(&self, id: &str) -> PersistentSettings {
        self.model_catalog
            .lock()
            .unwrap_or_else(|_| panic!("Model catalog lock was poisoned"))
            .iter()
            .find(|model| model.id == id)
            .unwrap_or_else(|| panic!("Missing Persistent model {id}"))
            .persistent
            .clone()
    }

    pub fn supports_image_input(&self, id: &str) -> bool {
        self.model_catalog
            .lock()
            .unwrap_or_else(|_| panic!("Model catalog lock was poisoned"))
            .iter()
            .find(|model| model.id == id)
            .unwrap_or_else(|| panic!("Model catalog has no input capabilities for {id}"))
            .supports_image_input()
    }

    pub async fn load_models(&self) -> Result<Vec<Model>, String> {
        let client = self.reply_client().await?;
        let directory: Directory = self
            .account
            .send_model_request(&(), async |_, credential, _| {
                // The service omits newer models from catalogs requested with older client versions.
                let request = client
                    .get(format!(
                        "https://chatgpt.com/backend-api/codex/models?client_version={}",
                        crate::release::CODEX_CLI_VERSION
                    ))
                    .timeout(Duration::from_secs(60));
                service::send("models", service::authorize(request, credential))
                    .await?
                    .json()
                    .await
                    .map_err(service::transport_error)
            })
            .await
            .map_err(service::request_error)?;
        let mut models = Vec::new();
        for item in directory.models {
            if item["slug"] != GPT_6_3_ASTRA
                || item["visibility"] != "list"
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
            let id = GPT_6_3_ASTRA;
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
            let model = Model::from_catalog(id.to_owned(), efforts, fast, item);
            tracing::debug!(id = %model.id, efforts = ?model.efforts, fast, capacity = ?model.capacity(), image_input = model.supports_image_input(), "已读取可选模型");
            models.push(model);
            break;
        }
        if models.is_empty() {
            return Err(format!(
                "当前账号的 Codex 模型目录中没有可用的 {GPT_6_3_ASTRA}。"
            ));
        }
        *self
            .model_catalog
            .lock()
            .unwrap_or_else(|_| panic!("Model catalog lock was poisoned")) = models.clone();
        Ok(models)
    }
}
