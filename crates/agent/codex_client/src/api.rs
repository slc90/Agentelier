use std::{
    path::PathBuf,
    sync::{Mutex, MutexGuard},
};

#[derive(Clone)]
pub struct ApiConfigSnapshot {
    pub enabled: bool,
    pub login_directory: Option<PathBuf>,
    pub version: u64,
}

pub struct ApiConfig {
    current: Mutex<ApiConfigSnapshot>,
    on_exhausted: Box<dyn Fn(u64) + Send + Sync>,
}

impl ApiConfig {
    pub fn new(on_exhausted: impl Fn(u64) + Send + Sync + 'static) -> Self {
        Self {
            current: Mutex::new(ApiConfigSnapshot {
                enabled: true,
                login_directory: None,
                version: 0,
            }),
            on_exhausted: Box::new(on_exhausted),
        }
    }

    pub fn exhaust(&self, version: u64) {
        let mut current = self.lock();
        if current.version == version && current.enabled {
            current.enabled = false;
            drop(current);
            (self.on_exhausted)(version);
        }
    }

    pub fn snapshot(&self) -> ApiConfigSnapshot {
        self.lock().clone()
    }

    pub fn update(&self, enabled: bool, login_directory: Option<PathBuf>) {
        let mut current = self.lock();
        let version = current
            .version
            .checked_add(1)
            .unwrap_or_else(|| panic!("API configuration versions exhausted"));
        *current = ApiConfigSnapshot {
            enabled,
            login_directory,
            version,
        };
    }

    fn lock(&self) -> MutexGuard<'_, ApiConfigSnapshot> {
        self.current
            .lock()
            .unwrap_or_else(|_| panic!("API configuration lock was poisoned"))
    }
}

const KEY_FILE: &str = "OpenAI-API.txt";

pub struct ApiKey(String);

impl ApiKey {
    pub async fn read(config: &ApiConfigSnapshot) -> Result<Self, String> {
        let directory = config
            .login_directory
            .as_ref()
            .ok_or("未配置登录目录，无法读取 OpenAI API Key。")?;
        let key = tokio::fs::read_to_string(directory.join(KEY_FILE))
            .await
            .map_err(|error| format!("无法读取 {KEY_FILE}：{error}"))?;
        let key = key.trim();
        if key.is_empty() {
            return Err(format!("{KEY_FILE} 内的 OpenAI API Key 为空。"));
        }
        Ok(Self(key.to_owned()))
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
