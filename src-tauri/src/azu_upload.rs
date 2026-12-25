//! AzuMeowSnap: upload a confirmed capture to azu-cat.com and copy its link.
//!
//! The personal upload key lives in Windows Credential Manager only. It is
//! never written to settings files or logs; logs keep at most its first 8
//! characters.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Manager, WebviewWindow};

const DEFAULT_BASE: &str = "https://azu-cat.com";
/// Test hook: only loopback addresses are accepted, so a release build can
/// never be pointed at another remote server through the environment. While
/// it is set, a separate test credential is used, so the real azu-cat key is
/// never sent to a local listener.
const BASE_OVERRIDE_ENV: &str = "AZUSNAP_UPLOAD_BASE";
const KEY_TARGET: &str = "AzuMeowSnap/azu-cat.com";
const TEST_KEY_TARGET: &str = "AzuMeowSnap/local-test";
const KEY_SERVICE: &str = "AzuMeowSnap";
const KEY_USER: &str = "upload-key";
const KEY_PREFIX: &str = "azk_";
const KEY_BODY_LEN: usize = 40;
pub const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;
const MAX_RESPONSE_BYTES: usize = 64 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// The whole upload, sending included, must finish in this time. A fixed 30
/// seconds failed every large capture on a slow line (12 MB at 3 Mbps takes
/// about 32 seconds), so each started MB adds 10 seconds.
fn upload_timeout(bytes: usize) -> Duration {
    const MB: usize = 1024 * 1024;
    Duration::from_secs(30 + 10 * bytes.div_ceil(MB) as u64)
}
pub const HOLDS: [&str; 11] = [
    "1h", "6h", "1d", "3d", "7d", "14d", "30d", "90d", "180d", "365d", "keep",
];

static UPLOADING: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CopyKind {
    Url,
    Bbcode,
    Page,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UploadOptions {
    pub hold: String,
    pub copy: CopyKind,
}

impl Default for UploadOptions {
    fn default() -> Self {
        Self {
            hold: "keep".into(),
            copy: CopyKind::Url,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadSettingsDto {
    pub configured: bool,
    pub key_prefix: Option<String>,
    pub hold: String,
    pub copy: CopyKind,
    pub holds: Vec<&'static str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadResult {
    pub url: String,
    pub page: Option<String>,
    pub bbcode: Option<String>,
}

impl UploadResult {
    pub fn pick(&self, kind: CopyKind) -> &str {
        match kind {
            CopyKind::Url => &self.url,
            CopyKind::Page => self.page.as_deref().unwrap_or(&self.url),
            CopyKind::Bbcode => self.bbcode.as_deref().unwrap_or(&self.url),
        }
    }

    /// The notice for what `pick` really copied: a missing BBCode or page link
    /// falls back to the image URL, and the notice says so.
    pub fn copied_notice(&self, kind: CopyKind) -> &'static str {
        match kind {
            CopyKind::Bbcode if self.bbcode.is_some() => "Uploaded, BBCode Copied",
            CopyKind::Page if self.page.is_some() => "Uploaded, File Page Link Copied",
            _ => "Uploaded, Link Copied",
        }
    }
}

pub fn is_valid_key(key: &str) -> bool {
    key.len() == KEY_PREFIX.len() + KEY_BODY_LEN
        && key.starts_with(KEY_PREFIX)
        && key[KEY_PREFIX.len()..].bytes().all(|b| b.is_ascii_alphanumeric())
}

fn key_prefix(key: &str) -> String {
    key.chars().take(8).collect()
}

pub(crate) fn is_valid_hold(hold: &str) -> bool {
    HOLDS.contains(&hold)
}

// ---------------------------------------------------------------------------
// Settings file (no secrets)
// ---------------------------------------------------------------------------

fn options_path(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    app.path()
        .app_config_dir()
        .map(|dir| dir.join("azu-upload.json"))
        .map_err(|_| "找不到設定資料夾。".to_string())
}

/// Settings page: a broken file shows the defaults so the user can save again.
pub fn load_options(app: &AppHandle) -> UploadOptions {
    load_options_strict(app).unwrap_or_default()
}

/// Upload: only a missing file means "defaults". A file that cannot be read
/// must not silently turn a time-limited upload into a permanent one.
fn load_options_strict(app: &AppHandle) -> Result<UploadOptions, String> {
    const BROKEN: &str = "讀不到上傳設定（保存時間），這張沒有上傳。請到設定頁重新選一次保存時間。";
    let path = options_path(app)?;
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(UploadOptions::default()),
        Err(_) => return Err(BROKEN.into()),
    };
    serde_json::from_slice::<UploadOptions>(&bytes)
        .ok()
        .filter(|options| is_valid_hold(&options.hold))
        .ok_or_else(|| BROKEN.to_string())
}

pub(crate) fn save_options(app: &AppHandle, options: &UploadOptions) -> Result<(), String> {
    let path = options_path(app)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|_| "無法建立設定資料夾。".to_string())?;
    }
    crate::state::save_preference_at(&path, options).map_err(|_| "無法儲存上傳設定。".to_string())
}

// ---------------------------------------------------------------------------
// Credential Manager
// ---------------------------------------------------------------------------

fn override_active() -> bool {
    std::env::var(BASE_OVERRIDE_ENV).is_ok_and(|value| is_loopback_base(&value))
}

fn entry() -> Result<keyring::Entry, String> {
    let target = if override_active() { TEST_KEY_TARGET } else { KEY_TARGET };
    keyring::Entry::new_with_target(target, KEY_SERVICE, KEY_USER)
        .map_err(|_| "無法使用 Windows 認證管理員。".to_string())
}

fn read_key() -> Result<Option<String>, String> {
    match entry()?.get_password() {
        Ok(key) if is_valid_key(&key) => Ok(Some(key)),
        Ok(_) => Ok(None),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => {
            log::warn!("[azu-upload] could not read the upload key: {error}");
            Err("無法從 Windows 認證管理員讀取上傳金鑰。".into())
        }
    }
}

fn store_key(key: &str) -> Result<(), String> {
    entry()?.set_password(key).map_err(|error| {
        log::warn!("[azu-upload] could not store the upload key: {error}");
        "無法把上傳金鑰存進 Windows 認證管理員。".to_string()
    })
}

fn delete_key() -> Result<(), String> {
    match entry()?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => {
            log::warn!("[azu-upload] could not delete the upload key: {error}");
            Err("無法從 Windows 認證管理員刪除上傳金鑰。".into())
        }
    }
}

fn settings_dto(app: &AppHandle) -> Result<UploadSettingsDto, String> {
    let key = read_key()?;
    let options = load_options(app);
    Ok(UploadSettingsDto {
        configured: key.is_some(),
        key_prefix: key.as_deref().map(key_prefix),
        hold: options.hold,
        copy: options.copy,
        holds: HOLDS.to_vec(),
    })
}

fn settings_window(window: &WebviewWindow) -> Result<(), String> {
    if window.label() != "library" {
        return Err("這個設定只能在設定頁修改。".into());
    }
    Ok(())
}

#[tauri::command]
pub fn azu_get_upload_settings(window: WebviewWindow) -> Result<UploadSettingsDto, String> {
    settings_window(&window)?;
    settings_dto(window.app_handle())
}

#[tauri::command]
pub fn azu_save_upload_key(window: WebviewWindow, key: String) -> Result<UploadSettingsDto, String> {
    settings_window(&window)?;
    let key = key.trim();
    if !is_valid_key(key) {
        return Err("金鑰格式不對：要是 azk_ 開頭，後面接 40 個英文字母或數字。".into());
    }
    store_key(key)?;
    log::info!("[azu-upload] upload key saved prefix={}", key_prefix(key));
    settings_dto(window.app_handle())
}

#[tauri::command]
pub fn azu_remove_upload_key(window: WebviewWindow) -> Result<UploadSettingsDto, String> {
    settings_window(&window)?;
    delete_key()?;
    log::info!("[azu-upload] upload key removed");
    settings_dto(window.app_handle())
}

#[tauri::command]
pub fn azu_set_upload_options(
    window: WebviewWindow,
    hold: String,
    copy: CopyKind,
) -> Result<UploadSettingsDto, String> {
    settings_window(&window)?;
    if !is_valid_hold(&hold) {
        return Err("保存時間不對。".into());
    }
    save_options(window.app_handle(), &UploadOptions { hold, copy })?;
    settings_dto(window.app_handle())
}

/// azu-cat's "My Files" page, where an upload key is made. Fixed here: the
/// window cannot ask for any other address, and nothing is sent to the site.
pub const KEY_PAGE: &str = "https://azu-cat.com/me";

#[tauri::command]
pub fn azu_open_upload_key_page(window: WebviewWindow) -> Result<(), String> {
    settings_window(&window)?;
    crate::updates::open_external_url(KEY_PAGE).map_err(|error| {
        log::warn!("[azu-upload] could not open the key page: {error}");
        "Couldn't open the azu-cat page. Open azu-cat.com/me in your browser.".to_string()
    })
}

// ---------------------------------------------------------------------------
// Upload
// ---------------------------------------------------------------------------

pub fn base_url() -> String {
    match std::env::var(BASE_OVERRIDE_ENV) {
        Ok(value) if is_loopback_base(&value) => value.trim_end_matches('/').to_string(),
        _ => DEFAULT_BASE.to_string(),
    }
}

fn is_loopback_base(value: &str) -> bool {
    let Ok(url) = url::Url::parse(value) else {
        return false;
    };
    url.scheme() == "http"
        && matches!(url.host_str(), Some("127.0.0.1") | Some("localhost"))
        && url.path().trim_end_matches('/').is_empty()
        && url.query().is_none()
        && url.username().is_empty()
}

/// Shrink oversized PNGs to JPEG before uploading. Returns the bytes and MIME.
fn prepare_body(png: Vec<u8>) -> Result<(Vec<u8>, &'static str), String> {
    if png.len() <= MAX_IMAGE_BYTES {
        return Ok((png, "image/png"));
    }
    let image = image::load_from_memory(&png).map_err(|_| "截圖檔案壞掉了，沒有上傳。".to_string())?;
    let rgb = image.to_rgb8();
    for quality in [90u8, 80, 70] {
        let mut out = Vec::new();
        let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
        encoder
            .encode_image(&rgb)
            .map_err(|_| "截圖太大，轉成 JPG 也失敗，沒有上傳。".to_string())?;
        if out.len() <= MAX_IMAGE_BYTES {
            return Ok((out, "image/jpeg"));
        }
    }
    Err("截圖太大（超過 20 MB），沒有上傳。".into())
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn client(base: &str) -> Result<reqwest::Client, String> {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
    let mut builder = reqwest::Client::builder();
    if !base.starts_with("https://") {
        // Loopback test server only: never route it through a system proxy.
        builder = builder.no_proxy();
    }
    builder
        .https_only(base.starts_with("https://"))
        .connect_timeout(CONNECT_TIMEOUT)
        .retry(reqwest::retry::never())
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("AzuMeowSnap/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|_| "無法建立網路連線。".to_string())
}

/// Parse the azu-cat response. Server-side limits can change, so failures show
/// the server's own message instead of hard-coded numbers.
pub fn parse_response(base: &str, status: u16, body: &[u8]) -> Result<UploadResult, String> {
    let value: serde_json::Value = serde_json::from_slice(body).map_err(|_| {
        if (200..300).contains(&status) {
            "伺服器回應看不懂（不是 JSON）。".to_string()
        } else {
            format!("上傳失敗（HTTP {status}），伺服器回應看不懂。")
        }
    })?;
    let text = |name: &str| {
        value
            .get(name)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    if !(200..300).contains(&status) {
        return Err(match text("error") {
            Some(message) => format!("上傳失敗：{message}"),
            None => format!("上傳失敗（HTTP {status}）。"),
        });
    }
    let url = text("url").ok_or_else(|| "伺服器回應缺少圖片網址。".to_string())?;
    if !is_server_link(base, &url) {
        return Err("伺服器回應的圖片網址不對，沒有複製。".into());
    }
    // Optional formats: anything that does not look right falls back to the
    // image URL instead of reaching the clipboard.
    let page = text("page").filter(|page| is_server_link(base, page));
    let bbcode = text("bbcode")
        .filter(|code| code.len() <= 4096 && !code.chars().any(char::is_control) && code.contains(url.as_str()));
    Ok(UploadResult { url, page, bbcode })
}

/// A link copied to the clipboard must point back to the upload server: same
/// scheme and port, the server's host or one of its subdomains (azu-cat serves
/// images from i.azu-cat.com), no credentials, no control characters.
fn is_server_link(base: &str, link: &str) -> bool {
    if link.len() > 2048 || link.chars().any(char::is_control) {
        return false;
    }
    let (Ok(base), Ok(link)) = (url::Url::parse(base), url::Url::parse(link)) else {
        return false;
    };
    let (Some(base_host), Some(host)) = (base.host_str(), link.host_str()) else {
        return false;
    };
    let same_site = host == base_host
        || (base.domain().is_some() && host.ends_with(&format!(".{base_host}")));
    link.scheme() == base.scheme()
        && same_site
        && link.port_or_known_default() == base.port_or_known_default()
        && link.username().is_empty()
        && link.password().is_none()
}

pub async fn upload_png(
    base: &str,
    key: &str,
    hold: &str,
    png: Vec<u8>,
) -> Result<UploadResult, String> {
    if png.is_empty() {
        return Err("截圖是空的，沒有上傳。".into());
    }
    if !is_valid_key(key) {
        return Err("還沒設定上傳金鑰：請到設定頁貼上 azu-cat 的上傳金鑰。".into());
    }
    if !is_valid_hold(hold) {
        return Err("保存時間不對，這張沒有上傳。請到設定頁重新選一次保存時間。".into());
    }
    let (body, mime) = prepare_body(png)?;
    let digest = sha256_hex(&body);
    let length = body.len();
    let url = format!("{base}/api/upload?kind=image&hold={hold}");
    let timeout = upload_timeout(length);
    let response = client(base)?
        .post(url)
        .timeout(timeout)
        .header(reqwest::header::AUTHORIZATION, format!("Bearer {key}"))
        .header(reqwest::header::CONTENT_TYPE, mime)
        .header("X-Content-SHA256", digest)
        .body(body)
        .send()
        .await
        .map_err(|error| {
            log::warn!("[azu-upload] request failed: timeout={} connect={}", error.is_timeout(), error.is_connect());
            if error.is_timeout() {
                format!("上傳逾時（{} 秒），沒有傳完。截圖已存進素材庫，請稍後再試。", timeout.as_secs())
            } else if error.is_connect() {
                "連不上 azu-cat.com，請檢查網路。".to_string()
            } else {
                "上傳時連線中斷，請稍後再試。".to_string()
            }
        })?;
    let status = response.status().as_u16();
    let mut bytes = Vec::new();
    let mut response = response;
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                if bytes.len() + chunk.len() > MAX_RESPONSE_BYTES {
                    return Err("伺服器回應太長，看不懂。".into());
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok(None) => break,
            Err(_) => return Err("讀取伺服器回應時連線中斷。".into()),
        }
    }
    log::info!("[azu-upload] status={status} bytes_sent={length} key={}", key_prefix(key));
    parse_response(base, status, &bytes)
}

/// Called after a capture is saved. Runs in the background; the outcome is
/// shown as a notice and, on success, the chosen link replaces the image on
/// the clipboard.
pub fn spawn_capture_upload(app: AppHandle, png: Vec<u8>, monitor: Option<tauri::Monitor>) {
    if UPLOADING.swap(true, Ordering::AcqRel) {
        crate::state::emit_hint(
            &app,
            "上一張還在上傳，這張已存進素材庫，沒有上傳。".into(),
            "exclamationmark.triangle.fill".into(),
            6000,
        );
        return;
    }
    // The capture image is already on the clipboard. If anything else is
    // copied while the upload runs, the link must not overwrite it.
    let clipboard_before = clipboard_sequence();
    tauri::async_runtime::spawn(async move {
        let outcome = async {
            let key = read_key()?.ok_or_else(|| {
                "還沒設定上傳金鑰：請到設定頁貼上 azu-cat 的上傳金鑰。截圖已存進素材庫。".to_string()
            })?;
            let options = load_options_strict(&app)?;
            let result = upload_png(&base_url(), &key, &options.hold, png).await?;
            let text = result.pick(options.copy).to_string();
            let notice = result.copied_notice(options.copy);
            if clipboard_before.is_some() && clipboard_sequence() != clipboard_before {
                return Err(format!(
                    "已上傳。剪貼簿裡已經是別的內容，沒有覆蓋。網址：{}",
                    result.url
                ));
            }
            crate::platform::write_text_to_clipboard(&text)
                .map_err(|_| format!("已上傳，但複製網址失敗：{}", result.url))?;
            Ok::<_, String>(notice)
        }
        .await;
        UPLOADING.store(false, Ordering::Release);
        // Let the capture's own "copied" card finish first so this result is
        // the last notice the user sees.
        for _ in 0..30 {
            let pending = app
                .state::<crate::state::AppState>()
                .pending_capture_completion
                .lock()
                .unwrap()
                .is_some();
            if !pending {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        match outcome {
            Ok(notice) => crate::state::emit_notice_on_monitor(
                &app,
                notice.into(),
                "checkmark.circle.fill".into(),
                monitor,
            ),
            Err(message) => {
                log::warn!("[azu-upload] upload failed");
                crate::state::emit_hint(&app, message, "exclamationmark.triangle.fill".into(), 8000);
            }
        }
    });
}

/// Windows clipboard change counter; `None` where it is not available.
fn clipboard_sequence() -> Option<u32> {
    #[cfg(windows)]
    {
        let number = unsafe { windows::Win32::System::DataExchange::GetClipboardSequenceNumber() };
        (number != 0).then_some(number)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_format_is_checked() {
        let good = format!("azk_{}", "a1B2".repeat(10));
        assert!(is_valid_key(&good));
        assert!(!is_valid_key("azk_short"));
        assert!(!is_valid_key(&format!("azx_{}", "a".repeat(40))));
        assert!(!is_valid_key(&format!("azk_{}-", "a".repeat(39))));
        assert!(!is_valid_key(&format!("azk_{}", "中".repeat(40))));
        assert!(!is_valid_key(""));
    }

    #[test]
    fn only_loopback_bases_override_the_server() {
        assert!(is_loopback_base("http://127.0.0.1:8787"));
        assert!(is_loopback_base("http://localhost:8787/"));
        assert!(!is_loopback_base("https://azu-cat.com"));
        assert!(!is_loopback_base("http://192.168.1.2:8787"));
        assert!(!is_loopback_base("http://127.0.0.1.example.com"));
        assert!(!is_loopback_base("http://127.0.0.1:8787/x?y=1"));
        assert!(!is_loopback_base("not a url"));
    }

    #[test]
    fn responses_are_parsed_with_chinese_errors() {
        let ok = br#"{"url":"https://azu-cat.com/i/a.png","page":"https://azu-cat.com/f/a","bbcode":"[img=https://azu-cat.com/i/a.png]"}"#;
        let result = parse_response(DEFAULT_BASE, 200, ok).unwrap();
        assert_eq!(result.pick(CopyKind::Url), "https://azu-cat.com/i/a.png");
        assert_eq!(result.pick(CopyKind::Page), "https://azu-cat.com/f/a");
        assert_eq!(result.pick(CopyKind::Bbcode), "[img=https://azu-cat.com/i/a.png]");
        assert_eq!(
            parse_response(DEFAULT_BASE, 429, "{\"error\":\"15 分鐘內傳太多了\",\"reason\":\"key_rate\"}".as_bytes()).unwrap_err(),
            "上傳失敗：15 分鐘內傳太多了"
        );
        assert!(parse_response(DEFAULT_BASE, 200, b"not json").unwrap_err().contains("JSON"));
        assert!(parse_response(DEFAULT_BASE, 200, b"{}").unwrap_err().contains("缺少"));
        assert!(parse_response(DEFAULT_BASE, 200, br#"{"url":"javascript:alert(1)"}"#).is_err());
        assert!(parse_response(DEFAULT_BASE, 502, b"<html>").unwrap_err().contains("502"));
    }

    #[test]
    fn only_links_back_to_the_upload_server_reach_the_clipboard() {
        // azu-cat serves images from its i. subdomain and pages from the main host.
        let real = br#"{"url":"https://i.azu-cat.com/ab/cd.png","page":"https://azu-cat.com/f/cd","bbcode":"[img=https://i.azu-cat.com/ab/cd.png]"}"#;
        let result = parse_response(DEFAULT_BASE, 200, real).unwrap();
        assert_eq!(result.pick(CopyKind::Url), "https://i.azu-cat.com/ab/cd.png");
        assert_eq!(result.pick(CopyKind::Page), "https://azu-cat.com/f/cd");
        assert_eq!(result.pick(CopyKind::Bbcode), "[img=https://i.azu-cat.com/ab/cd.png]");
        for bad in [
            r#"{"url":"https://evil.example/a.png"}"#,
            r#"{"url":"https://azu-cat.com.evil.example/a.png"}"#,
            r#"{"url":"http://i.azu-cat.com/a.png"}"#,
            r#"{"url":"https://user:pw@i.azu-cat.com/a.png"}"#,
            r#"{"url":"https://i.azu-cat.com:8443/a.png"}"#,
            r#"{"url":"https://i.azu-cat.com/a.png\nrm -rf /"}"#,
        ] {
            assert!(parse_response(DEFAULT_BASE, 200, bad.as_bytes()).is_err(), "{bad}");
        }
        // Bad optional formats fall back to the image URL instead of being copied.
        let odd = br#"{"url":"https://i.azu-cat.com/a.png","page":"https://evil.example/f/a","bbcode":"[img=https://evil.example/x.png]\ncurl evil"}"#;
        let result = parse_response(DEFAULT_BASE, 200, odd).unwrap();
        assert_eq!(result.pick(CopyKind::Page), "https://i.azu-cat.com/a.png");
        assert_eq!(result.pick(CopyKind::Bbcode), "https://i.azu-cat.com/a.png");
        // The local test server keeps its own host and port.
        let local = br#"{"url":"http://127.0.0.1:8787/i/a.png"}"#;
        assert!(parse_response("http://127.0.0.1:8787", 200, local).is_ok());
        assert!(parse_response("http://127.0.0.1:8787", 200, br#"{"url":"http://127.0.0.1:9999/i/a.png"}"#).is_err());
    }

    #[test]
    fn small_pngs_are_sent_as_is_and_hashes_are_hex() {
        let (body, mime) = prepare_body(vec![1, 2, 3]).unwrap();
        assert_eq!((body.as_slice(), mime), (&[1u8, 2, 3][..], "image/png"));
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    /// One-shot loopback HTTP server: records the request and answers with
    /// `status` and `body`. Never touches the real azu-cat.com.
    /// `{base}` in the body becomes the server's own address, like the real
    /// server answering with links on its own site.
    fn fake_server(status: u16, body: &'static str) -> (String, std::thread::JoinHandle<(String, Vec<u8>)>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let body = body.replace("{base}", &base);
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut data = Vec::new();
            let mut buffer = [0u8; 8192];
            let (head, length) = loop {
                let read = stream.read(&mut buffer).unwrap();
                data.extend_from_slice(&buffer[..read]);
                if let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&data[..end]).to_string();
                    let length = head
                        .lines()
                        .find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap()))
                        .unwrap_or(0);
                    data.drain(..end + 4);
                    break (head, length);
                }
            };
            while data.len() < length {
                let read = stream.read(&mut buffer).unwrap();
                data.extend_from_slice(&buffer[..read]);
            }
            let response = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).unwrap();
            (head, data)
        });
        (base, handle)
    }

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
    }

    #[test]
    fn uploads_raw_bytes_with_bearer_key_and_checksum_to_a_local_server() {
        let key = format!("azk_{}", "Test0".repeat(8));
        let (base, server) = fake_server(
            200,
            r#"{"url":"{base}/i/x.png","page":"{base}/f/x","bbcode":"[img={base}/i/x.png]"}"#,
        );
        let png = vec![0x89, b'P', b'N', b'G', 1, 2, 3];
        let result = runtime().block_on(upload_png(&base, &key, "30d", png.clone())).unwrap();
        assert_eq!(result.url, format!("{base}/i/x.png"));
        assert_eq!(result.pick(CopyKind::Page), format!("{base}/f/x"));
        let (head, body) = server.join().unwrap();
        let lower = head.to_ascii_lowercase();
        assert!(head.starts_with("POST /api/upload?kind=image&hold=30d HTTP/1.1"), "{head}");
        assert!(head.contains(&format!("Bearer {key}")) || lower.contains(&format!("bearer {}", key.to_ascii_lowercase())));
        assert!(lower.contains("content-type: image/png"));
        assert!(lower.contains(&format!("x-content-sha256: {}", sha256_hex(&png))));
        assert!(!lower.contains("origin:"));
        assert_eq!(body, png, "the body must be the raw image, not a multipart form");
    }

    #[test]
    fn server_errors_reach_the_user_in_chinese() {
        let key = format!("azk_{}", "Test0".repeat(8));
        let (base, server) = fake_server(401, r#"{"error":"金鑰錯誤或已作廢","reason":"key"}"#);
        let error = runtime().block_on(upload_png(&base, &key, "keep", vec![1, 2, 3])).unwrap_err();
        assert_eq!(error, "上傳失敗：金鑰錯誤或已作廢");
        server.join().unwrap();
    }

    #[test]
    fn missing_keys_and_unreachable_servers_fail_without_retrying() {
        let error = runtime().block_on(upload_png("http://127.0.0.1:9", "bad", "keep", vec![1])).unwrap_err();
        assert!(error.contains("上傳金鑰"));
        let key = format!("azk_{}", "Test0".repeat(8));
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let error = runtime().block_on(upload_png(&base, &key, "keep", vec![1])).unwrap_err();
        assert!(error.contains("連不上") || error.contains("中斷"), "{error}");
    }

    #[test]
    fn an_unknown_hold_is_refused_instead_of_kept_forever() {
        let key = format!("azk_{}", "Test0".repeat(8));
        // Port 9 has no listener: the hold check must fail before any request.
        let error = runtime().block_on(upload_png("http://127.0.0.1:9", &key, "forever", vec![1])).unwrap_err();
        assert!(error.contains("保存時間"), "{error}");
    }

    #[test]
    fn large_captures_get_more_time_than_small_ones() {
        const MB: usize = 1024 * 1024;
        assert_eq!(upload_timeout(1), Duration::from_secs(40));
        assert_eq!(upload_timeout(MB), Duration::from_secs(40));
        // 12 MB at 3 Mbps needs about 32 seconds; the old fixed 30 seconds cut it off.
        let twelve = upload_timeout(12 * MB);
        assert!(twelve >= Duration::from_secs(12 * 8 / 3 + 30), "{twelve:?}");
        assert_eq!(upload_timeout(MAX_IMAGE_BYTES), Duration::from_secs(230));
    }

    #[test]
    fn the_success_notice_names_what_was_really_copied() {
        let full = UploadResult {
            url: "https://azu-cat.com/i/x.png".into(),
            page: Some("https://azu-cat.com/f/x".into()),
            bbcode: Some("[img=https://azu-cat.com/i/x.png]".into()),
        };
        assert_eq!(full.copied_notice(CopyKind::Url), "Uploaded, Link Copied");
        assert_eq!(full.copied_notice(CopyKind::Bbcode), "Uploaded, BBCode Copied");
        assert_eq!(full.copied_notice(CopyKind::Page), "Uploaded, File Page Link Copied");
        let bare = UploadResult { url: full.url.clone(), page: None, bbcode: None };
        // pick() falls back to the image URL, so the notice must too.
        assert_eq!(bare.pick(CopyKind::Bbcode), bare.url);
        assert_eq!(bare.copied_notice(CopyKind::Bbcode), "Uploaded, Link Copied");
        assert_eq!(bare.copied_notice(CopyKind::Page), "Uploaded, Link Copied");
    }

    #[test]
    fn options_default_to_keep_and_direct_url() {
        let options = UploadOptions::default();
        assert_eq!(options.hold, "keep");
        assert_eq!(options.copy, CopyKind::Url);
        let parsed: UploadOptions = serde_json::from_str(r#"{"hold":"30d","copy":"bbcode"}"#).unwrap();
        assert_eq!(parsed, UploadOptions { hold: "30d".into(), copy: CopyKind::Bbcode });
    }
}
