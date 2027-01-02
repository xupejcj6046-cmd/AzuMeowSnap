//! AzuMeowSnap updates.
//!
//! Windows: the series one-click update (`azu-update`). The signed update list
//! is read first and only its notes are shown; nothing is downloaded until the
//! user presses "Download Update". The files are checked against the list, the
//! program closes, a helper swaps them and starts the new version, and the old
//! version is deleted only after the new one reports that it started.
//!
//! Other systems only announce a newer release: HEAD `releases/latest` and read
//! the tag from the `Location` redirect, so only the release marked Latest
//! counts and there is no API rate limit. If the redirect cannot be read, fall
//! back to the API list, skipping drafts and prereleases. Both steps share one
//! 5-second deadline.

// The announce-only checker is used off Windows (and by its tests).
#![cfg_attr(windows, allow(dead_code))]

use serde::Serialize;
use std::time::{Duration, Instant};

pub const REPOSITORY: &str = "xupejcj6046-cmd/AzuMeowSnap";
const DEADLINE: Duration = Duration::from_secs(5);
/// Fork build number; release tags look like `v1.7.3-azusnap.1`.
pub const FORK_BUILD: u32 = 3;
/// The version as one constant: it must equal the release version exactly
/// (the update compares it, and the release script looks for it in the exe).
/// Keep the number after `-azusnap.` equal to `FORK_BUILD`.
pub const VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "-azusnap.3");

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfoDto {
    pub current_version: String,
    pub latest_version: Option<String>,
    pub has_update: bool,
    /// Release notes from the signed update list (Windows).
    pub notes: Option<String>,
    /// The update can be downloaded and installed in the app (Windows).
    pub can_install: bool,
}

pub fn current_version() -> String {
    VERSION.to_string()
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

/// `Ok(None)`: the repository has no published release yet.
async fn latest_tag() -> Result<Option<String>, String> {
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
            return Ok(Some(tag));
        }
    }
    let remaining = DEADLINE
        .checked_sub(started.elapsed())
        .filter(|left| *left > Duration::from_millis(200))
        .ok_or_else(|| "timed out".to_string())?;
    let response = client
        .get(format!("https://api.github.com/repos/{REPOSITORY}/releases?per_page=10"))
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .timeout(remaining)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status().as_u16()));
    }
    let releases: Vec<serde_json::Value> = response.json().await.map_err(|e| e.to_string())?;
    Ok(newest_published_tag(&releases))
}

/// Newest published tag from the API list: drafts and prereleases are
/// skipped. A tag in our format wins over any other tag.
fn newest_published_tag(releases: &[serde_json::Value]) -> Option<String> {
    let published = releases
        .iter()
        .filter(|r| r["draft"] != true && r["prerelease"] != true)
        .filter_map(|r| r["tag_name"].as_str());
    published
        .clone()
        .filter_map(|tag| parse_tag(tag).map(|parts| (parts, tag)))
        .max_by_key(|(parts, _)| *parts)
        .map(|(_, tag)| tag.to_string())
        .or_else(|| published.into_iter().next().map(str::to_string))
}

#[cfg(windows)]
mod one_click {
    use super::{current_version, UpdateInfoDto, REPOSITORY, VERSION};
    use azu_update::{Config, Error, Kind, Notice, Ready, Update};
    use serde::Serialize;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, OnceLock};
    use tauri::ipc::Channel;

    static FOUND: Mutex<Option<Update>> = Mutex::new(None);
    static READY: Mutex<Option<Ready>> = Mutex::new(None);
    static CANCEL: AtomicBool = AtomicBool::new(false);
    static NOTICE: Mutex<Option<RolledBackDto>> = Mutex::new(None);

    #[derive(Clone, Debug, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct RolledBackDto {
        pub version: String,
        pub reason: String,
    }

    #[derive(Clone, Debug, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct ProgressDto {
        pub downloaded: u64,
        pub total: u64,
    }

    pub fn config() -> &'static Config {
        static CONFIG: OnceLock<Config> = OnceLock::new();
        CONFIG.get_or_init(|| Config::new("AzuMeowSnap", VERSION, REPOSITORY, Kind::Portable))
    }

    pub fn startup() {
        let notice = azu_update::startup(config());
        log::info!("[update] startup notice={notice:?}");
        if let Notice::RolledBack { version, reason } = notice {
            *NOTICE.lock().unwrap_or_else(|e| e.into_inner()) = Some(RolledBackDto { version, reason });
        }
    }

    /// What the front end shows for an error: a fixed code, never a path.
    fn code(error: &Error) -> String {
        match error {
            Error::NeedsManual { .. } => "manual",
            Error::Cancelled => "cancelled",
            Error::Busy => "busy",
            Error::DiskSpace { .. } => "disk",
            Error::Network => "network",
            Error::Signature | Error::Manifest(_) | Error::BadFile(_) => "verify",
            Error::Io(_) => "io",
        }
        .to_string()
    }

    pub async fn check() -> Result<UpdateInfoDto, String> {
        let found = tauri::async_runtime::spawn_blocking(|| azu_update::check(config()))
            .await
            .map_err(|_| "Couldn't check for updates. Try again.".to_string())?
            .map_err(|error| {
                log::info!("[update] check failed: {error:?}");
                "Couldn't check for updates. Try again.".to_string()
            })?;
        let dto = UpdateInfoDto {
            current_version: current_version(),
            latest_version: found.as_ref().map(|u| u.version.clone()),
            has_update: found.is_some(),
            notes: found.as_ref().map(|u| u.notes.trim().to_string()).filter(|n| !n.is_empty()),
            can_install: found.is_some(),
        };
        *FOUND.lock().unwrap_or_else(|e| e.into_inner()) = found;
        Ok(dto)
    }

    pub async fn download(on_event: Channel<ProgressDto>) -> Result<(), String> {
        let update = FOUND.lock().unwrap_or_else(|e| e.into_inner()).clone().ok_or("check")?;
        // A download kept from before (the library page was reloaded, or the
        // user downloads again) holds the update lock for this process: let it
        // go first, or this download would answer "busy" until Kiri restarts.
        drop(READY.lock().unwrap_or_else(|e| e.into_inner()).take());
        CANCEL.store(false, Ordering::SeqCst);
        let ready = tauri::async_runtime::spawn_blocking(move || {
            azu_update::download(config(), &update, &CANCEL, &mut |downloaded, total| {
                let _ = on_event.send(ProgressDto { downloaded, total });
            })
        })
        .await
        .map_err(|_| "io".to_string())?
        .map_err(|error| {
            log::info!("[update] download failed: {error:?}");
            code(&error)
        })?;
        *READY.lock().unwrap_or_else(|e| e.into_inner()) = Some(ready);
        Ok(())
    }

    /// Windows that may hold work that is not saved yet: the image editor and the
    /// viewer (video projects). `app.exit` does not ask them before closing.
    pub(crate) fn has_unsaved_work_window(labels: impl IntoIterator<Item = String>) -> bool {
        labels.into_iter().any(|label| label.starts_with("editor-") || label.starts_with("viewer-"))
    }

    pub fn install(app: &tauri::AppHandle) -> Result<(), String> {
        use tauri::Manager;
        // Quitting now would drop an edit, a capture or a recording that is not
        // saved: ask to finish those first. The download stays ready.
        if has_unsaved_work_window(app.webview_windows().into_keys())
            || crate::windows_elevation::session_active(app)
        {
            return Err("editor".into());
        }
        // Taken: a failed install cannot be tried again with the same download
        // (the front end checks again instead).
        let ready = READY.lock().unwrap_or_else(|e| e.into_inner()).take().ok_or("download")?;
        log::info!("[update] installing {}", ready.version());
        ready.install_and_restart().map_err(|error| {
            log::info!("[update] install failed: {error:?}");
            code(&error)
        })?;
        // The helper waits for this process to end before it swaps the files.
        crate::azu_report_glue::finish();
        app.exit(0);
        Ok(())
    }

    pub fn cancel() {
        CANCEL.store(true, Ordering::SeqCst);
    }

    pub fn confirm() {
        azu_update::confirm_started(config());
    }

    pub fn notice() -> Option<RolledBackDto> {
        NOTICE.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

/// Finish or undo an interrupted update (Windows). Call once at start.
pub fn startup() {
    #[cfg(windows)]
    one_click::startup();
}

#[tauri::command]
pub async fn azu_check_update(webview: tauri::Webview) -> Result<UpdateInfoDto, String> {
    library_only(&webview)?;
    #[cfg(windows)]
    {
        one_click::check().await
    }
    #[cfg(not(windows))]
    {
        announce().await
    }
}

/// Downloads and checks the update found by the last check. Errors are codes:
/// `manual` (this folder cannot update itself: open the Releases page),
/// `cancelled`, `busy`, `disk`, `network`, `verify`, `io`, `check`.
#[cfg(windows)]
#[tauri::command]
pub async fn azu_update_download(webview: tauri::Webview, on_event: tauri::ipc::Channel<one_click::ProgressDto>) -> Result<(), String> {
    library_only(&webview)?;
    one_click::download(on_event).await
}
#[cfg(not(windows))]
#[tauri::command]
pub async fn azu_update_download(webview: tauri::Webview) -> Result<(), String> {
    library_only(&webview)?;
    Err("manual".into())
}

/// Closes the program; a helper swaps the files and starts the new version.
#[cfg(windows)]
#[tauri::command]
pub fn azu_update_install(webview: tauri::Webview) -> Result<(), String> {
    use tauri::Manager;
    library_only(&webview)?;
    one_click::install(webview.app_handle())
}
#[cfg(not(windows))]
#[tauri::command]
pub fn azu_update_install(webview: tauri::Webview) -> Result<(), String> {
    library_only(&webview)?;
    Err("manual".into())
}

#[tauri::command]
pub fn azu_update_cancel(webview: tauri::Webview) -> Result<(), String> {
    library_only(&webview)?;
    #[cfg(windows)]
    one_click::cancel();
    Ok(())
}

/// The library window is up: this version started fine, the backup of the
/// previous one can go.
#[tauri::command]
pub fn azu_update_confirm(webview: tauri::Webview) -> Result<(), String> {
    library_only(&webview)?;
    #[cfg(windows)]
    one_click::confirm();
    Ok(())
}

/// Once: the update to `version` did not start and the previous version is back.
#[cfg(windows)]
#[tauri::command]
pub fn azu_update_notice(webview: tauri::Webview) -> Result<Option<one_click::RolledBackDto>, String> {
    library_only(&webview)?;
    Ok(one_click::notice())
}
#[cfg(not(windows))]
#[tauri::command]
pub fn azu_update_notice(webview: tauri::Webview) -> Result<Option<()>, String> {
    library_only(&webview)?;
    Ok(None)
}

/// Every update command: only the library window shows the update section.
fn library_only(webview: &tauri::Webview) -> Result<(), String> {
    if webview.label() == "library" {
        Ok(())
    } else {
        Err("This command is unavailable from this window.".into())
    }
}

#[cfg(not(windows))]
async fn announce() -> Result<UpdateInfoDto, String> {
    let current = current_version();
    let latest = latest_tag().await.map_err(|error| {
        log::info!("[update] check failed: {error}");
        "Couldn't check for updates. Try again.".to_string()
    })?;
    // No published release yet: the current build is the newest one.
    let has_update = latest.as_deref().is_some_and(|tag| is_newer(tag, &current));
    Ok(UpdateInfoDto {
        current_version: current,
        latest_version: latest.map(|tag| tag.trim_start_matches('v').to_string()),
        has_update,
        notes: None,
        can_install: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn installing_waits_for_editors_and_viewers_to_close() {
        let labels = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        assert!(!one_click::has_unsaved_work_window(labels(&["library", "toast", "overlay"])));
        assert!(one_click::has_unsaved_work_window(labels(&["library", "editor-0a1b"])));
        assert!(one_click::has_unsaved_work_window(labels(&["viewer-42", "library"])));
        // the check runs before the download is taken, so it can be retried
        let source = include_str!("azu_update_check.rs");
        let install = &source[source.find("pub fn install(app").unwrap()..];
        assert!(install.find("has_unsaved_work_window").unwrap() < install.find(".take()").unwrap());
        assert!(install.find("session_active").unwrap() < install.find(".take()").unwrap());
    }

    #[cfg(windows)]
    #[test]
    fn downloading_again_lets_go_of_the_kept_download_first() {
        // azu-update opens its lock file with no sharing: even this process
        // cannot open it a second time while a kept download holds it.
        use std::os::windows::fs::OpenOptionsExt;
        let folder = tempfile::tempdir().unwrap();
        let open = || std::fs::OpenOptions::new().create(true).write(true).truncate(false)
            .share_mode(0).open(folder.path().join("lock"));
        let held = open().unwrap();
        assert!(open().is_err(), "a kept download blocks the next one");
        drop(held);
        assert!(open().is_ok(), "once it is let go, downloading works again");
        // so the kept download is let go before the new one starts
        let source = include_str!("azu_update_check.rs");
        let download = &source[source.find("pub async fn download(on_event").unwrap()..];
        let download = &download[..download.find("\n    }\n").unwrap()];
        assert!(download.find("READY.lock()").unwrap() < download.find("azu_update::download(").unwrap());
        assert!(download[..download.find("azu_update::download(").unwrap()].contains(".take());"));
    }

    #[test]
    fn every_update_command_is_for_the_library_window_only() {
        let source = include_str!("azu_update_check.rs");
        let mut commands = 0;
        for (at, _) in source.match_indices("#[tauri::command]") {
            let body = &source[at..];
            let body = &body[..body.find("\n}").unwrap()];
            commands += 1;
            assert!(body.contains("library_only(&webview)?"), "{}", body.lines().nth(1).unwrap_or_default());
        }
        assert!(commands >= 6, "{commands}");
    }

    #[test]
    fn the_version_constant_matches_the_fork_build() {
        assert_eq!(VERSION, format!("{}-azusnap.{FORK_BUILD}", env!("CARGO_PKG_VERSION")));
    }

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

    #[test]
    fn api_fallback_picks_the_newest_published_release() {
        let releases = serde_json::json!([
            {"tag_name": "v1.7.3-azusnap.1", "draft": false, "prerelease": false},
            {"tag_name": "v1.7.4-azusnap.3", "draft": false, "prerelease": true},
            {"tag_name": "v1.7.4-azusnap.2", "draft": false, "prerelease": false},
            {"tag_name": "v9.9.9-azusnap.9", "draft": true, "prerelease": false}
        ]);
        assert_eq!(
            newest_published_tag(releases.as_array().unwrap()).as_deref(),
            Some("v1.7.4-azusnap.2")
        );
        // A repository with no published release is not an error.
        assert_eq!(newest_published_tag(&[]), None);
        let drafts_only = serde_json::json!([{"tag_name": "v1.0.0-azusnap.1", "draft": true}]);
        assert_eq!(newest_published_tag(drafts_only.as_array().unwrap()), None);
    }
}
