use crate::api_config::{ApiConfig, ApiConfigSnapshot};
use reqwest::{Client, RequestBuilder, StatusCode};
use serde::{Deserialize, de::DeserializeOwned};
use std::{fmt, time::Duration};

pub(crate) mod images;

const BASE_URL: &str = "https://api.openai.com/v1";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(300);
const KEY_FILE: &str = "OpenAI-API.txt";

pub(crate) struct OpenAiApi {
    client: Client,
    key: String,
}

#[derive(Debug)]
pub(crate) enum ApiError {
    Request(String),
    Service {
        status: StatusCode,
        code: Option<String>,
        message: Option<String>,
    },
}

pub(crate) enum ApiRoute {
    Disabled,
    OpenAi { version: u64, api: OpenAiApi },
}

impl ApiError {
    pub(crate) fn code(&self) -> Option<&str> {
        match self {
            Self::Service { code, .. } => code.as_deref(),
            Self::Request(_) => None,
        }
    }
}

#[derive(Deserialize)]
struct ErrorBody {
    error: ServiceError,
}

#[derive(Deserialize)]
struct ServiceError {
    code: Option<String>,
    message: Option<String>,
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Request(reason) => f.write_str(reason),
            Self::Service {
                status,
                code,
                message,
            } => {
                write!(f, "OpenAI API 返回 HTTP {status}")?;
                if let Some(code) = code {
                    write!(f, " ({code})")?;
                }
                if let Some(message) = message {
                    write!(f, "：{message}")?;
                }
                Ok(())
            }
        }
    }
}

impl OpenAiApi {
    pub(crate) async fn route(config: &ApiConfig) -> Result<ApiRoute, ApiError> {
        loop {
            let snapshot = config.snapshot();
            if !snapshot.enabled {
                return Ok(ApiRoute::Disabled);
            }
            let api = Self::new(&snapshot).await;
            let current = config.snapshot();
            if current.version == snapshot.version && current.enabled {
                return api.map(|api| ApiRoute::OpenAi {
                    version: snapshot.version,
                    api,
                });
            }
        }
    }

    async fn new(config: &ApiConfigSnapshot) -> Result<Self, ApiError> {
        let directory = config
            .login_directory
            .as_ref()
            .ok_or_else(|| ApiError::Request("未配置登录目录，无法读取 OpenAI API Key。".into()))?;
        let key = tokio::fs::read_to_string(directory.join(KEY_FILE))
            .await
            .map_err(|error| ApiError::Request(format!("无法读取 {KEY_FILE}：{error}")))?;
        let key = key.trim();
        if key.is_empty() {
            return Err(ApiError::Request(format!(
                "{KEY_FILE} 内的 OpenAI API Key 为空。"
            )));
        }
        let client = Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|error| ApiError::Request(format!("无法初始化 OpenAI API 连接：{error}")))?;
        Ok(Self {
            client,
            key: key.to_owned(),
        })
    }

    pub(crate) fn post(&self, path: &str) -> RequestBuilder {
        self.client
            .post(format!("{BASE_URL}/{path}"))
            .bearer_auth(&self.key)
    }

    pub(crate) async fn send<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
    ) -> Result<T, ApiError> {
        let response = request.send().await.map_err(|error| {
            ApiError::Request(format!("OpenAI API 请求失败：{}", error.without_url()))
        })?;
        let status = response.status();
        if !status.is_success() {
            let body = response.json::<ErrorBody>().await.ok();
            return Err(ApiError::Service {
                status,
                code: body
                    .as_ref()
                    .and_then(|body| body.error.code.as_ref())
                    .map(|code| self.redact(code)),
                message: body
                    .and_then(|body| body.error.message)
                    .map(|message| self.redact(&message)),
            });
        }
        response.json().await.map_err(|error| {
            ApiError::Request(format!("无法读取 OpenAI API 响应：{}", error.without_url()))
        })
    }

    fn redact(&self, value: &str) -> String {
        value.replace(&self.key, "[hidden]")
    }
}
