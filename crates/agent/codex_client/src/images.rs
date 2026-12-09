use crate::{CodexClient, service};
use agentelier_agent_account::AccountBinding;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

const GENERATION_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Deserialize)]
struct ImageResponse {
    data: Vec<GeneratedImage>,
}

#[derive(Deserialize)]
struct GeneratedImage {
    b64_json: String,
}

impl CodexClient {
    pub async fn generate_image(
        &self,
        account: AccountBinding,
        turn_id: &str,
        prompt: &str,
    ) -> Result<Vec<u8>, String> {
        let client = service::client()?;
        let body =
            json!({"model": "gpt-image-2", "prompt": prompt, "quality": "auto", "size": "auto"});
        let response: ImageResponse = self
            .account
            .send_bound_model_request(Some(account), &body, async |body, credential, boundary| {
                let request = client
                    .post("https://chatgpt.com/backend-api/codex/images/generations")
                    .timeout(GENERATION_TIMEOUT)
                    .header("x-codex-image-turn-id", turn_id)
                    .json(body);
                let response = service::send(service::authorize(request, credential)).await?;
                boundary.mark_started();
                response.json().await.map_err(service::transport_error)
            })
            .await
            .map_err(service::request_error)?;
        let image = response
            .data
            .into_iter()
            .next()
            .ok_or("生成服务没有返回图片。")?;
        STANDARD
            .decode(image.b64_json)
            .map_err(|error| format!("生成服务返回了无效的图片数据：{error}"))
    }
}
