use super::{AuthorizationError, CLIENT_ID, ISSUER};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use std::{
    fmt,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(PartialEq, Eq)]
pub struct CodexIdentity {
    pub subject: String,
    pub workspace_id: String,
}

#[derive(PartialEq, Eq)]
pub struct CodexAccountSummary {
    pub identity: CodexIdentity,
    pub email: Option<String>,
}

#[derive(PartialEq, Eq)]
pub struct CodexCredentials {
    tokens: TokenResponse,
    summary: CodexAccountSummary,
    expires_at: u64,
}

impl fmt::Debug for CodexCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CodexCredentials").finish_non_exhaustive()
    }
}

#[derive(Deserialize, PartialEq, Eq)]
pub(super) struct TokenResponse {
    #[serde(default)]
    id_token: String,
    #[serde(default)]
    access_token: String,
    #[serde(default)]
    refresh_token: String,
    expires_in: Option<u64>,
}

#[derive(Deserialize)]
struct IdClaims {
    #[serde(flatten)]
    common: Claims,
    aud: Audience,
    azp: Option<String>,
    email: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Audience {
    Single(String),
    Multiple(Vec<String>),
}

impl Audience {
    fn is_codex(&self) -> bool {
        let audiences = match self {
            Self::Single(audience) => std::slice::from_ref(audience),
            Self::Multiple(audiences) => audiences,
        };
        matches!(audiences, [audience] if audience == CLIENT_ID)
    }
}

#[derive(Deserialize)]
struct Claims {
    iss: String,
    sub: String,
    exp: u64,
    #[serde(rename = "https://api.openai.com/auth")]
    auth: AuthClaims,
}

#[derive(Deserialize)]
struct AuthClaims {
    chatgpt_account_id: String,
    chatgpt_user_id: Option<String>,
    user_id: Option<String>,
}

impl AuthClaims {
    fn user_id(&self) -> Option<&str> {
        self.chatgpt_user_id.as_deref().or(self.user_id.as_deref())
    }
}

impl Claims {
    fn valid(&self) -> bool {
        self.iss == ISSUER && valid_id(&self.sub) && valid_id(&self.auth.chatgpt_account_id)
    }
}

impl CodexCredentials {
    pub(super) fn from_response(tokens: TokenResponse) -> Result<Self, AuthorizationError> {
        if [
            &tokens.id_token,
            &tokens.access_token,
            &tokens.refresh_token,
        ]
        .into_iter()
        .any(|token| token.trim().is_empty())
        {
            return Err(AuthorizationError::MissingTokens);
        }
        let id: IdClaims = decode_claims(&tokens.id_token)?;
        let access: Claims = decode_claims(&tokens.access_token)?;
        if !id.common.valid()
            || !access.valid()
            || !id.aud.is_codex()
            || id.azp.as_deref().is_some_and(|party| party != CLIENT_ID)
        {
            return Err(AuthorizationError::InvalidClaims);
        }
        if id.common.sub != access.sub
            || id.common.auth.chatgpt_account_id != access.auth.chatgpt_account_id
            || matches!((id.common.auth.user_id(), access.auth.user_id()), (Some(a), Some(b)) if a != b)
        {
            return Err(AuthorizationError::IdentityMismatch);
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| AuthorizationError::Clock)?
            .as_secs();
        let expires_at = match tokens.expires_in {
            Some(seconds) => access.exp.min(now.saturating_add(seconds)),
            None => access.exp,
        };
        if id.common.exp <= now || expires_at <= now {
            return Err(AuthorizationError::ExpiredTokens);
        }
        let summary = CodexAccountSummary {
            identity: CodexIdentity {
                subject: id.common.sub,
                workspace_id: access.auth.chatgpt_account_id,
            },
            email: id.email.filter(|email| {
                email.contains('@')
                    && email.len() <= 254
                    && !email
                        .chars()
                        .any(|ch| ch.is_whitespace() || ch.is_control())
            }),
        };
        Ok(Self {
            tokens,
            summary,
            expires_at,
        })
    }

    pub fn summary(&self) -> &CodexAccountSummary {
        &self.summary
    }

    pub fn expires_at(&self) -> u64 {
        self.expires_at
    }
}

fn decode_claims<T: serde::de::DeserializeOwned>(token: &str) -> Result<T, AuthorizationError> {
    let mut segments = token.split('.');
    let (Some(header), Some(payload), Some(signature), None) = (
        segments.next(),
        segments.next(),
        segments.next(),
        segments.next(),
    ) else {
        return Err(AuthorizationError::InvalidClaims);
    };
    if signature.is_empty() || URL_SAFE_NO_PAD.decode(signature).is_err() {
        return Err(AuthorizationError::InvalidClaims);
    }
    // The fixed HTTPS token endpoint authenticates the provider for this code flow.
    let header: serde_json::Value = decode_segment(header)?;
    if header["alg"] != "RS256" {
        return Err(AuthorizationError::InvalidClaims);
    }
    decode_segment(payload)
}

fn decode_segment<T: serde::de::DeserializeOwned>(segment: &str) -> Result<T, AuthorizationError> {
    let bytes = URL_SAFE_NO_PAD
        .decode(segment)
        .map_err(|_| AuthorizationError::InvalidClaims)?;
    serde_json::from_slice(&bytes).map_err(|_| AuthorizationError::InvalidClaims)
}

fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'|' | b'.' | b':')
        })
}
