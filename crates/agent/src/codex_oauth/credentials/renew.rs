use super::{CodexCredentials, TokenSet, unix_time};
use crate::codex_oauth::{AuthorizationError, CLIENT_ID, TOKEN_TIMEOUT, TOKEN_URL, token_client};
use reqwest::{ClientBuilder, StatusCode};
use serde::Deserialize;
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefreshError {
    Reauthorize,
    IdentityChanged,
    Network,
    TimedOut,
    Rejected(StatusCode),
    InvalidResponse,
    Credentials(AuthorizationError),
}

impl fmt::Display for RefreshError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Reauthorize => f.write_str("Codex 续期授权已失效，请重新登录"),
            Self::IdentityChanged => f.write_str("续期返回了不同的账号或工作区，请重新登录"),
            Self::Network => f.write_str("无法连接 Codex 服务以续期"),
            Self::TimedOut => f.write_str("等待 Codex 凭据续期超时"),
            Self::Rejected(status) => write!(f, "Codex 服务拒绝凭据续期（HTTP {status}）"),
            Self::InvalidResponse => f.write_str("Codex 凭据续期响应无效"),
            Self::Credentials(reason) => reason.fmt(f),
        }
    }
}

impl std::error::Error for RefreshError {}

#[derive(Deserialize)]
struct RefreshResponse {
    id_token: Option<String>,
    access_token: Option<String>,
    refresh_token: Option<String>,
    expires_in: Option<u64>,
}

impl CodexCredentials {
    pub(crate) async fn renew(&self) -> Result<Self, RefreshError> {
        self.renew_at(TOKEN_URL, token_client(TOKEN_TIMEOUT)).await
    }

    pub(in crate::codex_oauth) async fn renew_at(
        &self,
        url: &str,
        client: ClientBuilder,
    ) -> Result<Self, RefreshError> {
        let response = client
            .build()
            .map_err(network_error)?
            .post(url)
            .form(&[
                ("grant_type", "refresh_token"),
                ("client_id", CLIENT_ID),
                ("refresh_token", self.tokens.refresh_token.as_str()),
            ])
            .send()
            .await
            .map_err(network_error)?;
        let status = response.status();
        if !status.is_success() {
            let body = response.json::<serde_json::Value>().await;
            return Err(match body {
                Ok(body) if permanently_rejected(&body["error"]) => RefreshError::Reauthorize,
                Err(reason) if reason.is_timeout() => RefreshError::TimedOut,
                _ => RefreshError::Rejected(status),
            });
        }
        let response: RefreshResponse = response.json().await.map_err(network_error)?;
        let now = unix_time().map_err(RefreshError::Credentials)?;
        let expiry_limit = match response.expires_in {
            Some(seconds) => now.saturating_add(seconds),
            None if response.access_token.is_some() => u64::MAX,
            None => self.expires_at,
        };
        let new_id = response.id_token.is_some();
        let tokens = TokenSet {
            id_token: response
                .id_token
                .unwrap_or_else(|| self.tokens.id_token.clone()),
            access_token: response
                .access_token
                .unwrap_or_else(|| self.tokens.access_token.clone()),
            refresh_token: response
                .refresh_token
                .unwrap_or_else(|| self.tokens.refresh_token.clone()),
        };
        let (renewed, id_expiry) =
            Self::from_tokens(tokens, expiry_limit).map_err(|reason| match reason {
                AuthorizationError::IdentityMismatch => RefreshError::IdentityChanged,
                reason => RefreshError::Credentials(reason),
            })?;
        if renewed.summary.identity != self.summary.identity {
            return Err(RefreshError::IdentityChanged);
        }
        if new_id && id_expiry <= now {
            return Err(RefreshError::Credentials(AuthorizationError::ExpiredTokens));
        }
        Ok(renewed)
    }
}

fn network_error(error: reqwest::Error) -> RefreshError {
    if error.is_timeout() {
        RefreshError::TimedOut
    } else if error.is_decode() {
        RefreshError::InvalidResponse
    } else {
        RefreshError::Network
    }
}

fn permanently_rejected(error: &serde_json::Value) -> bool {
    let code = error.as_str().or_else(|| error["code"].as_str());
    matches!(
        code,
        Some(
            "invalid_grant"
                | "refresh_token_expired"
                | "refresh_token_reused"
                | "refresh_token_invalidated"
                | "refresh_token_revoked"
                | "invalid_refresh_token"
        )
    )
}
