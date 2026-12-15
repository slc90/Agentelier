use crate::{CodexClient, service};
use agentelier_agent_account::AccountBinding;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

const IMAGE_REQUEST_TIMEOUT: Duration = Duration::from_secs(300);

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
        let body =
            json!({"model": "gpt-image-2", "prompt": prompt, "quality": "auto", "size": "auto"});
        self.request_image(account, turn_id, "generations", &body)
            .await
    }

    pub async fn edit_image(
        &self,
        account: AccountBinding,
        turn_id: &str,
        prompt: &str,
        reference: &str,
    ) -> Result<Vec<u8>, String> {
        let body = json!({
            "model": "gpt-image-2", "prompt": prompt, "quality": "auto", "size": "auto",
            "background": "opaque", "images": [{"image_url": reference}],
        });
        self.request_image(account, turn_id, "edits", &body).await
    }

    async fn request_image(
        &self,
        account: AccountBinding,
        turn_id: &str,
        operation: &str,
        body: &serde_json::Value,
    ) -> Result<Vec<u8>, String> {
        let client = service::client()?;
        let url = format!("https://chatgpt.com/backend-api/codex/images/{operation}");
        let response: ImageResponse = self
            .account
            .send_bound_model_request(Some(account), body, async |body, credential, boundary| {
                let request = client
                    .post(&url)
                    .timeout(IMAGE_REQUEST_TIMEOUT)
                    .header("x-codex-image-turn-id", turn_id)
                    .json(body);
                let response =
                    service::send("image", service::authorize(request, credential)).await?;
                boundary.mark_started();
                response.json().await.map_err(service::transport_error)
            })
            .await
            .map_err(service::request_error)?;
        let image = response
            .data
            .into_iter()
            .next()
            .ok_or("Codex 图片服务没有返回图片。")?;
        STANDARD
            .decode(image.b64_json)
            .map_err(|error| format!("Codex 图片服务返回了无效的图片数据：{error}"))
    }
}
