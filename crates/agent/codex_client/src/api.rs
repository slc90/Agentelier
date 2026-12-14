use crate::CodexClient;
use std::time::Duration;

const KEY_FILE: &str = "OpenAI-API.txt";
const DECISIONS_URL: &str = "https://api.openai.com/v1/decisions";
const WARMUP_TIMEOUT: Duration = Duration::from_secs(4);

pub struct ApiKey(String);

impl CodexClient {
    pub async fn warm_decisions_connection(&self) -> Result<(), String> {
        // Any HTTP status completes the handshake without supplying credentials or model input.
        self.decisions_client()
            .await?
            .head(DECISIONS_URL)
            .timeout(WARMUP_TIMEOUT)
            .send()
            .await
            .map(drop)
            .map_err(|error| {
                if error.is_timeout() {
                    "等待预连接响应超时".to_owned()
                } else {
                    crate::service::transport_error(error.without_url())
                        .cause
                        .message()
                        .to_owned()
                }
            })
    }

    pub async fn decisions_request(&self) -> Result<reqwest::RequestBuilder, String> {
        let key = self.api_key().await?;
        let client = self.decisions_client().await?;
        Ok(key.authorize(client.post(DECISIONS_URL)))
    }

    pub async fn api_key(&self) -> Result<ApiKey, String> {
        let directory = self
            .api_directory()
            .ok_or("未配置登录目录，无法读取 OpenAI API Key。")?;
        let key = tokio::fs::read_to_string(directory.join(KEY_FILE))
            .await
            .map_err(|error| format!("无法读取 {KEY_FILE}：{error}"))?;
        let key = key.trim();
        if key.is_empty() {
            return Err(format!("{KEY_FILE} 内的 OpenAI API Key 为空。"));
        }
        Ok(ApiKey(key.to_owned()))
    }
}

impl ApiKey {
    pub(crate) fn fingerprint(&self) -> [u8; 32] {
        use sha2::{Digest, Sha256};
        Sha256::digest(self.0.as_bytes()).into()
    }

    pub fn authorize(&self, request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        request.bearer_auth(&self.0)
    }

    pub fn redact(&self, value: &str) -> String {
        let value = value.replace(&self.0, "[hidden]");
        let mut result = String::new();
        let mut rest = value.as_str();
        while let Some((prefix, key)) = rest.split_once("sk-") {
            result.push_str(prefix);
            result.push_str("[hidden]");
            rest = key.trim_start_matches(|c: char| {
                c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '*')
            });
        }
        result.push_str(rest);
        result
    }
}
