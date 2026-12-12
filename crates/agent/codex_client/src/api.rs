use crate::CodexClient;

const KEY_FILE: &str = "OpenAI-API.txt";

pub struct ApiKey(String);

impl CodexClient {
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
