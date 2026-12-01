use crate::{account::Agent, service};
use serde::Deserialize;
use serde_json::Value;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    pub id: String,
    pub efforts: Vec<String>,
    pub fast: bool,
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
