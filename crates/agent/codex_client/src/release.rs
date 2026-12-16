use semver::Version;
use serde::Deserialize;
use std::time::Duration;

// Advance only after reviewing the intervening CLI changes.
pub(crate) const CODEX_CLI_VERSION: &str = "0.178.0";
const CHECK_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
}

pub async fn codex_update_available() -> Result<bool, String> {
    let baseline = Version::parse(CODEX_CLI_VERSION)
        .unwrap_or_else(|error| panic!("Invalid Codex CLI baseline: {error}"));
    let release = crate::service::client()?
        .get("https://api.github.com/repos/openai/codex/releases/latest")
        .header(
            reqwest::header::USER_AGENT,
            concat!("Agentelier/", env!("CARGO_PKG_VERSION")),
        )
        .timeout(CHECK_TIMEOUT)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| error.to_string())?
        .json::<Release>()
        .await
        .map_err(|error| error.to_string())?;
    if release.draft || release.prerelease {
        return Ok(false);
    }
    let tag = release
        .tag_name
        .strip_prefix("rust-v")
        .ok_or("无法识别 Codex CLI 发布标签")?;
    let latest = Version::parse(tag).map_err(|error| error.to_string())?;
    Ok(latest.pre.is_empty() && latest.cmp_precedence(&baseline).is_gt())
}
