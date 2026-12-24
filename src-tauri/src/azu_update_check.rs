//! AzuMeowSnap series update check: only tells the user a newer release
//! exists; the user downloads it from the Releases page.
//!
//! HEAD `releases/latest` and read the tag from the `Location` redirect, so
//! only the release marked Latest counts and there is no API rate limit. If
//! the redirect cannot be read, fall back to the API list, skipping drafts and
//! prereleases. Both steps share one 5-second deadline.

use serde::Serialize;
use std::time::{Duration, Instant};

pub const REPOSITORY: &str = "xupejcj6046-cmd/AzuMeowSnap";
const DEADLINE: Duration = Duration::from_secs(5);
/// Fork build number; release tags look like `v1.7.3-azusnap.1`.
pub const FORK_BUILD: u32 = 1;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfoDto {
    pub current_version: String,
    pub latest_version: Option<String>,
    pub has_update: bool,
}

pub fn current_version() -> String {
    format!("{}-azusnap.{FORK_BUILD}", env!("CARGO_PKG_VERSION"))
}

/// Parse `v1.7.3-azusnap.2` into comparable parts.
pub fn parse_tag(tag: &str) -> Option<(u64, u64, u64, u64)> {
    let tag = tag.trim().trim_start_matches('v');
    let (base, build) = tag.split_once("-azusnap.")?;
    let mut parts = base.split('.').map(|p| p.parse::<u64>().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    if parts.next().is_some() {
        return None;
    }
    Some((version.0, version.1, version.2, build.parse().ok()?))
}

pub fn tag_from_location(location: &str) -> Option<String> {
    let path = location.split(['?', '#']).next()?;
    let tag = path.rsplit_once("/releases/tag/")?.1;
    let tag = percent_encoding::percent_decode_str(tag).decode_utf8().ok()?;
    (!tag.is_empty() && !tag.contains('/')).then(|| tag.into_owned())
}

pub fn is_newer(latest: &str, current: &str) -> bool {
    matches!((parse_tag(latest), parse_tag(current)), (Some(a), Some(b)) if a > b)
}

fn client() -> Result<reqwest::Client, String> {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
    reqwest::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .timeout(DEADLINE)
        .user_agent(concat!("AzuMeowSnap/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())
}

async fn latest_tag() -> Result<String, String> {
    let started = Instant::now();
    let client = client()?;
    let head = client
        .head(format!("https://github.com/{REPOSITORY}/releases/latest"))
        .send()
        .await;
    if let Ok(response) = head {
        if let Some(tag) = response
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .and_then(tag_from_location)
        {
            return Ok(tag);
        }
    }
    let remaining = DEADLINE
        .checked_sub(started.elapsed())
        .filter(|left| *left > Duration::from_millis(200))
        .ok_or_else(|| "timed out".to_string())?;
    let releases: Vec<serde_json::Value> = client
        .get(format!("https://api.github.com/repos/{REPOSITORY}/releases?per_page=10"))
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .timeout(remaining)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    releases
        .iter()
        .filter(|r| r["draft"] != true && r["prerelease"] != true)
        .find_map(|r| r["tag_name"].as_str().map(str::to_string))
        .ok_or_else(|| "no release".to_string())
}

#[tauri::command]
pub async fn azu_check_update() -> Result<UpdateInfoDto, String> {
    let current = current_version();
    let latest = latest_tag().await.map_err(|error| {
        log::info!("[update] check failed: {error}");
        "Couldn't check for updates. Try again.".to_string()
    })?;
    let has_update = is_newer(&latest, &current);
    Ok(UpdateInfoDto {
        current_version: current,
        latest_version: Some(latest.trim_start_matches('v').to_string()),
        has_update,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_and_redirects_are_read() {
        assert_eq!(parse_tag("v1.7.3-azusnap.2"), Some((1, 7, 3, 2)));
        assert_eq!(parse_tag("1.10.0-azusnap.12"), Some((1, 10, 0, 12)));
        assert_eq!(parse_tag("v1.7.3"), None);
        assert_eq!(parse_tag("v1.7-azusnap.1"), None);
        assert_eq!(
            tag_from_location("https://github.com/a/b/releases/tag/v1.7.3-azusnap.2").as_deref(),
            Some("v1.7.3-azusnap.2")
        );
        assert_eq!(tag_from_location("https://github.com/a/b/releases"), None);
        assert!(is_newer("v1.7.3-azusnap.2", "1.7.3-azusnap.1"));
        assert!(is_newer("v1.8.0-azusnap.1", "1.7.3-azusnap.9"));
        assert!(!is_newer("v1.7.3-azusnap.1", "1.7.3-azusnap.1"));
        assert!(!is_newer("garbage", "1.7.3-azusnap.1"));
    }
}
