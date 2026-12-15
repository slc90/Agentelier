use crate::{CodexClient, service};
use serde::Deserialize;
use std::time::Duration;

const USAGE_URL: &str = "https://chatgpt.com/backend-api/wham/usage";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const FIVE_HOURS_SECONDS: u32 = 5 * 60 * 60;
const WEEK_SECONDS: u32 = 7 * 24 * 60 * 60;
const FULL_PERCENT: u32 = 100;

#[derive(Clone, Copy, Default)]
pub struct CodexUsage {
    pub five_hour: Option<CodexUsageWindow>,
    pub week: Option<CodexUsageWindow>,
}

#[derive(Clone, Copy)]
pub struct CodexUsageWindow {
    pub remaining_percent: u32,
    pub reset_at_unix: Option<i64>,
}

#[derive(Deserialize)]
struct UsageResponse {
    rate_limit: Option<RateLimit>,
}

#[derive(Deserialize)]
struct RateLimit {
    primary_window: Option<Window>,
    secondary_window: Option<Window>,
}

#[derive(Deserialize)]
struct Window {
    limit_window_seconds: u32,
    used_percent: u32,
    reset_at: Option<i64>,
}

impl CodexClient {
    pub async fn account_usage(&self) -> Result<CodexUsage, String> {
        let credential = self
            .account
            .access_credential()
            .await
            .map_err(|error| error.to_string())?;
        let request = self
            .reply_client()
            .await?
            .get(USAGE_URL)
            .timeout(REQUEST_TIMEOUT);
        let response: UsageResponse =
            service::send("usage", service::authorize(request, &credential))
                .await
                .map_err(|error| error.cause.message().to_owned())?
                .json()
                .await
                .map_err(|error| service::transport_error(error).cause.message().to_owned())?;

        let mut usage = CodexUsage::default();
        if let Some(limits) = response.rate_limit {
            for window in [limits.primary_window, limits.secondary_window]
                .into_iter()
                .flatten()
            {
                let slot = match window.limit_window_seconds {
                    FIVE_HOURS_SECONDS => &mut usage.five_hour,
                    WEEK_SECONDS => &mut usage.week,
                    _ => continue,
                };
                slot.get_or_insert(CodexUsageWindow {
                    remaining_percent: FULL_PERCENT.saturating_sub(window.used_percent),
                    reset_at_unix: window.reset_at.filter(|&time| time > 0),
                });
            }
        }
        Ok(usage)
    }
}
