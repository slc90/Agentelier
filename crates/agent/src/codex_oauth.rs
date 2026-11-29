use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::{Client, ClientBuilder, StatusCode};
use sha2::{Digest, Sha256};
use std::{fmt, net::Ipv4Addr, time::Duration};
use tokio::{net::TcpListener, time::Instant};
use tokio_util::sync::CancellationToken;
use tracing::{debug, error, info};
use url::Url;

mod callback;
mod credentials;

pub(crate) use credentials::unix_time;
pub use credentials::{
    CodexAccountSummary, CodexCredentials, CodexIdentity, CredentialDirectoryError,
    CredentialStore, CredentialStoreError, RefreshError,
};

#[cfg(test)]
pub(crate) mod tests;

const ISSUER: &str = "https://auth.openai.com";
const AUTHORIZE_URL: &str = "https://auth.openai.com/oauth/authorize";
const TOKEN_URL: &str = "https://auth.openai.com/oauth/token";
const CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
const SCOPE: &str = "openid profile email offline_access api.connectors.read api.connectors.invoke";
const PREFERRED_PORT: u16 = 1455;
const FALLBACK_PORT: u16 = 1457;
const CALLBACK_PATH: &str = "/auth/callback";
const AUTHORIZATION_TIMEOUT: Duration = Duration::from_mins(5);
const TOKEN_TIMEOUT: Duration = Duration::from_secs(30);
const RANDOM_BYTES: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthorizationError {
    Random,
    Listen,
    Cancelled,
    TimedOut,
    Denied,
    InvalidCallback,
    Provider,
    Exchange,
    ExchangeTimedOut,
    ExchangeRejected(StatusCode),
    InvalidTokenResponse,
    MissingTokens,
    InvalidClaims,
    IdentityMismatch,
    ExpiredTokens,
    Clock,
}

impl fmt::Display for AuthorizationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Random => "无法生成本次 Codex 授权所需的随机数据",
            Self::Listen => "无法监听本机 Codex 授权回调",
            Self::Cancelled => "已取消 Codex 浏览器授权",
            Self::TimedOut => "Codex 浏览器授权超时",
            Self::Denied => "用户拒绝了 Codex 浏览器授权",
            Self::InvalidCallback => "本次 Codex 授权的回调参数无效",
            Self::Provider => "Codex 授权服务未完成授权",
            Self::Exchange => "无法完成 Codex 令牌交换",
            Self::ExchangeTimedOut => "Codex 令牌交换超时",
            Self::ExchangeRejected(status) => {
                return write!(f, "Codex 服务拒绝令牌交换（HTTP {}）", status.as_u16());
            }
            Self::InvalidTokenResponse => "Codex 令牌响应格式无效",
            Self::MissingTokens => "Codex 令牌响应缺少必要令牌",
            Self::InvalidClaims => "Codex 令牌声明无效",
            Self::IdentityMismatch => "Codex 令牌的主体或工作区不一致",
            Self::ExpiredTokens => "Codex 返回了已过期的令牌",
            Self::Clock => "无法确定 Codex 凭据的有效期",
        })
    }
}

impl std::error::Error for AuthorizationError {}

pub struct BrowserAuthorization {
    operation_id: u64,
    listener: TcpListener,
    authorization_url: Url,
    redirect_uri: String,
    state: String,
    verifier: String,
    deadline: Instant,
}

impl BrowserAuthorization {
    pub async fn start(operation_id: u64) -> Result<Self, AuthorizationError> {
        info!(operation_id, "发起 Codex 浏览器授权");
        let result = Self::bind(operation_id).await;
        match &result {
            Ok(_) => debug!(operation_id, "Codex 授权回调监听已就绪"),
            Err(reason) => error!(operation_id, %reason, "Codex 浏览器授权失败"),
        }
        result
    }

    async fn bind(operation_id: u64) -> Result<Self, AuthorizationError> {
        let deadline = Instant::now() + AUTHORIZATION_TIMEOUT;
        let state = random_url_token()?;
        let verifier = random_url_token()?;
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let listener = match TcpListener::bind((Ipv4Addr::LOCALHOST, PREFERRED_PORT)).await {
            Ok(listener) => listener,
            Err(_) => TcpListener::bind((Ipv4Addr::LOCALHOST, FALLBACK_PORT))
                .await
                .map_err(|_| AuthorizationError::Listen)?,
        };
        let port = listener
            .local_addr()
            .map_err(|_| AuthorizationError::Listen)?
            .port();
        let redirect_uri = format!("http://127.0.0.1:{port}{CALLBACK_PATH}");
        let mut authorization_url = Url::parse(AUTHORIZE_URL)
            .unwrap_or_else(|_| panic!("Invalid static Codex authorization endpoint"));
        authorization_url.query_pairs_mut().extend_pairs([
            ("response_type", "code"),
            ("client_id", CLIENT_ID),
            ("redirect_uri", &redirect_uri),
            ("scope", SCOPE),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("state", &state),
            ("prompt", "select_account"),
            ("codex_cli_simplified_flow", "true"),
            ("id_token_add_organizations", "true"),
            ("originator", "agentelier"),
        ]);
        Ok(Self {
            operation_id,
            listener,
            authorization_url,
            redirect_uri,
            state,
            verifier,
            deadline,
        })
    }

    pub fn authorization_url(&self) -> &str {
        self.authorization_url.as_str()
    }

    pub async fn complete(
        self,
        cancellation: &CancellationToken,
    ) -> Result<CodexCredentials, AuthorizationError> {
        self.complete_with(cancellation, TOKEN_URL, token_client(TOKEN_TIMEOUT))
            .await
    }

    async fn complete_with(
        self,
        cancellation: &CancellationToken,
        token_url: &str,
        client: ClientBuilder,
    ) -> Result<CodexCredentials, AuthorizationError> {
        let operation_id = self.operation_id;
        let result = tokio::select! {
            biased;
            () = cancellation.cancelled() => Err(AuthorizationError::Cancelled),
            () = tokio::time::sleep_until(self.deadline) => Err(AuthorizationError::TimedOut),
            result = self.exchange(token_url, client) => result,
        };
        drop(self);
        match &result {
            Ok(_) => info!(operation_id, "Codex 浏览器授权完成"),
            Err(reason @ (AuthorizationError::Cancelled | AuthorizationError::Denied)) => {
                info!(operation_id, %reason, "Codex 浏览器授权结束");
            }
            Err(reason) => error!(operation_id, %reason, "Codex 浏览器授权失败"),
        }
        result
    }

    async fn exchange(
        &self,
        token_url: &str,
        client: ClientBuilder,
    ) -> Result<CodexCredentials, AuthorizationError> {
        let code = callback::wait_for_code(&self.listener, &self.state).await?;
        let client = client.build().map_err(|_| AuthorizationError::Exchange)?;
        let response = client
            .post(token_url)
            .form(&[
                ("grant_type", "authorization_code"),
                ("client_id", CLIENT_ID),
                ("code", &code),
                ("code_verifier", &self.verifier),
                ("redirect_uri", &self.redirect_uri),
            ])
            .send()
            .await
            .map_err(exchange_error)?;
        if !response.status().is_success() {
            return Err(AuthorizationError::ExchangeRejected(response.status()));
        }
        let tokens = response.json().await.map_err(exchange_error)?;
        CodexCredentials::from_response(tokens)
    }
}

fn token_client(timeout: Duration) -> ClientBuilder {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .timeout(timeout)
}

fn random_url_token() -> Result<String, AuthorizationError> {
    let mut bytes = [0; RANDOM_BYTES];
    getrandom::fill(&mut bytes).map_err(|_| AuthorizationError::Random)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn exchange_error(error: reqwest::Error) -> AuthorizationError {
    if error.is_timeout() {
        AuthorizationError::ExchangeTimedOut
    } else if error.is_decode() {
        AuthorizationError::InvalidTokenResponse
    } else {
        AuthorizationError::Exchange
    }
}
