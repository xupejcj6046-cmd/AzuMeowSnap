//! AzuMeowSnap settings export / import (series rule).
//!
//! The file holds the interface language, the visible global shortcuts, the
//! annotation styling, the upload options and the recording choices (format,
//! sound, pointer, click effect, length caps, GIF quality). It never holds the azu-cat
//! upload key: that stays in Windows Credential Manager only. Machine-bound
//! settings (library folder, login startup, registration backup) are left out.
//!
//! Import checks the whole file before changing anything; fields missing from
//! older files take their defaults. The current settings are saved to
//! `settings-before-import.json` first, and can be put back from there.

use crate::azu_upload::{self, CopyKind};
use crate::core::annotation::AnnotationAppearance;
use crate::shortcut_settings::{self, ShortcutAction};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut};

pub const FORMAT: &str = "AzuMeowSnap-settings";
pub const VERSION: u64 = 1;
const BACKUP_FILE: &str = "settings-before-import.json";
const MAX_FILE_BYTES: u64 = 256 * 1024;
/// Global shortcuts carried in the file: recording came back on 12/25 (錄 GIF 與短影片).
/// 文字辨識和重截上次的範圍（12/29）還沒放進來：要改檔案格式，之後另外做。
const SHORTCUTS: [(ShortcutAction, &str); 3] = [
    (ShortcutAction::Capture, "capture"),
    (ShortcutAction::Library, "library"),
    (ShortcutAction::Record, "record"),
];

/// Everything an export carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub language: String,
    /// `None`: the shortcut is turned off.
    pub capture_shortcut: Option<String>,
    pub library_shortcut: Option<String>,
    pub annotation: AnnotationAppearance,
    pub upload_hold: String,
    pub upload_copy: CopyKind,
    /// 截圖含游標
    pub screenshot_cursor: bool,
    pub record_shortcut: Option<String>,
    /// Remembered recording choices. The microphone device is left out: it
    /// belongs to this computer.
    pub recording: crate::core::policy::RecordingOptions,
    pub gif_quality: crate::core::gif_quality::GifQuality,
}

/// The recording choices a settings file may carry, checked like the panel.
fn portable_recording(options: &crate::core::policy::RecordingOptions) -> crate::core::policy::RecordingOptions {
    crate::core::policy::RecordingOptions { microphone_device_id: None, ..options.normalized().preferences() }
}

impl Default for Snapshot {
    fn default() -> Self {
        let upload = azu_upload::UploadOptions::default();
        Self {
            language: "zh-Hant".into(),
            capture_shortcut: Some(ShortcutAction::Capture.default_binding().to_string()),
            library_shortcut: Some(ShortcutAction::Library.default_binding().to_string()),
            annotation: AnnotationAppearance::default(),
            upload_hold: upload.hold,
            upload_copy: upload.copy,
            screenshot_cursor: false,
            record_shortcut: Some(ShortcutAction::Record.default_binding().to_string()),
            recording: portable_recording(&crate::core::policy::RecordingOptions::default()),
            gif_quality: crate::core::gif_quality::GifQuality::default(),
        }
    }
}

impl Snapshot {
    fn shortcut(&self, action: ShortcutAction) -> Option<&str> {
        match action {
            ShortcutAction::Capture => self.capture_shortcut.as_deref(),
            ShortcutAction::Library => self.library_shortcut.as_deref(),
            ShortcutAction::Record => self.record_shortcut.as_deref(),
            _ => None,
        }
    }

    fn shortcut_mut(&mut self, action: ShortcutAction) -> &mut Option<String> {
        match action {
            ShortcutAction::Library => &mut self.library_shortcut,
            ShortcutAction::Record => &mut self.record_shortcut,
            _ => &mut self.capture_shortcut,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FileOut<'a> {
    format: &'static str,
    version: u64,
    app_version: String,
    exported_at: String,
    settings: SettingsOut<'a>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SettingsOut<'a> {
    language: &'a str,
    shortcuts: Map<String, Value>,
    annotation_appearance: &'a AnnotationAppearance,
    upload: UploadOut<'a>,
    screenshot_cursor: bool,
    recording: &'a crate::core::policy::RecordingOptions,
    gif_quality: crate::core::gif_quality::GifQuality,
}

#[derive(Serialize)]
struct UploadOut<'a> {
    hold: &'a str,
    copy: CopyKind,
}

/// The JSON written to disk. The upload key is not part of `Snapshot`, so it
/// cannot end up here.
pub fn to_json(snapshot: &Snapshot) -> Result<Vec<u8>, String> {
    let shortcuts = SHORTCUTS
        .iter()
        .map(|(action, name)| {
            let value = snapshot.shortcut(*action).map_or(Value::Null, |key| Value::String(key.into()));
            ((*name).to_string(), value)
        })
        .collect();
    let file = FileOut {
        format: FORMAT,
        version: VERSION,
        app_version: crate::azu_update_check::current_version(),
        exported_at: chrono::Local::now().to_rfc3339(),
        settings: SettingsOut {
            language: &snapshot.language,
            shortcuts,
            annotation_appearance: &snapshot.annotation,
            upload: UploadOut { hold: &snapshot.upload_hold, copy: snapshot.upload_copy },
            screenshot_cursor: snapshot.screenshot_cursor,
            recording: &snapshot.recording,
            gif_quality: snapshot.gif_quality,
        },
    };
    serde_json::to_vec_pretty(&file).map_err(|_| "無法產生設定檔。".to_string())
}

/// Checks the whole file. Any problem rejects it, so nothing is half-applied.
pub fn parse(bytes: &[u8]) -> Result<Snapshot, String> {
    const NOT_OURS: &str = "這不是阿梓喵截的設定檔（可能是別的程式的檔案），沒有匯入。";
    let root: Value = serde_json::from_slice(bytes)
        .map_err(|_| "設定檔壞掉了（不是正確的 JSON），沒有匯入。".to_string())?;
    let root = root.as_object().ok_or(NOT_OURS)?;
    if root.get("format").and_then(Value::as_str) != Some(FORMAT) {
        return Err(NOT_OURS.into());
    }
    let version = root
        .get("version")
        .and_then(Value::as_u64)
        .ok_or_else(|| "設定檔缺少版本號，沒有匯入。".to_string())?;
    if version == 0 {
        return Err("設定檔的版本號不對，沒有匯入。".into());
    }
    if version > VERSION {
        return Err("這個設定檔是用比較新的阿梓喵截匯出的，請先更新阿梓喵截再匯入。".into());
    }
    let empty = Map::new();
    let settings = match root.get("settings") {
        None => &empty,
        Some(value) => value.as_object().ok_or("設定檔的內容格式不對，沒有匯入。")?,
    };

    let mut snapshot = Snapshot::default();
    if let Some(value) = settings.get("language") {
        let language = value.as_str().filter(|code| crate::core::locale::is_language(code));
        snapshot.language = language.ok_or("設定檔裡的「語言」不對，沒有匯入。")?.to_string();
    }
    if let Some(value) = settings.get("shortcuts") {
        let shortcuts = value.as_object().ok_or("設定檔裡的「快捷鍵」格式不對，沒有匯入。")?;
        for (action, name) in SHORTCUTS {
            let Some(value) = shortcuts.get(name) else { continue };
            let slot = snapshot.shortcut_mut(action);
            *slot = match value {
                Value::Null => None,
                Value::String(key) => {
                    let parsed = shortcut_settings::parse(key)
                        .map_err(|_| format!("設定檔裡的快捷鍵「{key}」看不懂，沒有匯入。"))?;
                    Some(parsed.to_string())
                }
                _ => return Err("設定檔裡的「快捷鍵」格式不對，沒有匯入。".into()),
            };
        }
        for (index, (first, _)) in SHORTCUTS.iter().enumerate() {
            for (second, _) in &SHORTCUTS[index + 1..] {
                let key = snapshot.shortcut(*first);
                if key.is_some() && key == snapshot.shortcut(*second) {
                    return Err(format!("設定檔裡「{}」和「{}」用了同一個快捷鍵，沒有匯入。",
                        action_label(*first), action_label(*second)));
                }
            }
        }
    }
    if let Some(value) = settings.get("annotationAppearance") {
        // Missing fields take defaults; unknown fields or wrong types are refused.
        let appearance: AnnotationAppearance = serde_json::from_value(value.clone())
            .map_err(|_| "設定檔裡的「標註樣式」格式不對，沒有匯入。".to_string())?;
        snapshot.annotation = appearance.normalized();
    }
    if let Some(value) = settings.get("upload") {
        let upload = value.as_object().ok_or("設定檔裡的「上傳」格式不對，沒有匯入。")?;
        if let Some(hold) = upload.get("hold") {
            let hold = hold.as_str().filter(|hold| azu_upload::is_valid_hold(hold));
            snapshot.upload_hold = hold.ok_or("設定檔裡的「保存時間」不對，沒有匯入。")?.to_string();
        }
        if let Some(copy) = upload.get("copy") {
            snapshot.upload_copy = serde_json::from_value(copy.clone())
                .map_err(|_| "設定檔裡的「上傳後複製」不對，沒有匯入。".to_string())?;
        }
    }
    if let Some(value) = settings.get("screenshotCursor") {
        // Only true or false; older files without it mean off.
        snapshot.screenshot_cursor =
            value.as_bool().ok_or("設定檔裡的「截圖包含滑鼠游標」不對，沒有匯入。")?;
    }
    if let Some(value) = settings.get("recording") {
        // Missing fields take defaults; wrong types are refused; caps outside
        // the offered choices fall back to the defaults, like the panel.
        const BAD_RECORDING: &str = "設定檔裡的「錄影選項」格式不對，沒有匯入。";
        let given = value.as_object().ok_or(BAD_RECORDING)?;
        let mut merged = serde_json::to_value(crate::core::policy::RecordingOptions::default())
            .map_err(|_| BAD_RECORDING.to_string())?;
        if let Some(fields) = merged.as_object_mut() {
            fields.extend(given.iter().map(|(name, value)| (name.clone(), value.clone())));
        }
        let options: crate::core::policy::RecordingOptions =
            serde_json::from_value(merged).map_err(|_| BAD_RECORDING.to_string())?;
        snapshot.recording = portable_recording(&options);
    }
    if let Some(value) = settings.get("gifQuality") {
        snapshot.gif_quality = serde_json::from_value(value.clone())
            .map_err(|_| "設定檔裡的「GIF 畫質」不對，沒有匯入。".to_string())?;
    }
    Ok(snapshot)
}

fn current(app: &AppHandle) -> Snapshot {
    let upload = azu_upload::load_options(app);
    let annotation = *app
        .state::<crate::state::AppState>()
        .saved_annotation_appearance
        .lock()
        .unwrap();
    Snapshot {
        language: crate::state::load_language(app),
        capture_shortcut: shortcut_settings::current(app, ShortcutAction::Capture).map(|key| key.to_string()),
        library_shortcut: shortcut_settings::current(app, ShortcutAction::Library).map(|key| key.to_string()),
        annotation,
        upload_hold: upload.hold,
        upload_copy: upload.copy,
        screenshot_cursor: crate::state::load_screenshot_cursor(app),
        record_shortcut: shortcut_settings::current(app, ShortcutAction::Record).map(|key| key.to_string()),
        recording: portable_recording(&app.state::<crate::state::AppState>().saved_recording_options.lock().unwrap()),
        gif_quality: crate::state::load_gif_quality(app),
    }
}

/// Applies a checked snapshot. Returns what could not be applied.
fn apply(app: &AppHandle, snapshot: &Snapshot) -> Vec<String> {
    let mut problems = apply_without_shortcuts(app, snapshot);
    problems.extend(apply_shortcuts(&mut NativeShortcuts(app), snapshot));
    problems
}

/// Everything but the shortcuts. Returns what could not be applied.
fn apply_without_shortcuts(app: &AppHandle, snapshot: &Snapshot) -> Vec<String> {
    let mut problems = Vec::new();

    if crate::state::save_language(app, &snapshot.language).is_ok() {
        let _ = app.emit("language-changed", &snapshot.language);
        let _ = crate::refresh_tray_menu(app, &snapshot.language);
    } else {
        problems.push("語言沒有存成功。".to_string());
    }

    {
        let state = app.state::<crate::state::AppState>();
        let mut saved = state.saved_annotation_appearance.lock().unwrap();
        if crate::state::save_annotation_appearance(app, &snapshot.annotation).is_ok() {
            *saved = snapshot.annotation;
            let _ = app.emit("annotation-appearance-changed", snapshot.annotation);
        } else {
            problems.push("標註樣式沒有存成功。".to_string());
        }
    }

    let upload = azu_upload::UploadOptions { hold: snapshot.upload_hold.clone(), copy: snapshot.upload_copy };
    if azu_upload::save_options(app, &upload).is_err() {
        problems.push("上傳設定沒有存成功。".to_string());
    }
    if crate::state::save_screenshot_cursor(app, snapshot.screenshot_cursor).is_err() {
        problems.push("「截圖包含滑鼠游標」沒有存成功。".to_string());
    }
    {
        let state = app.state::<crate::state::AppState>();
        let mut saved = state.saved_recording_options.lock().unwrap();
        // This computer's microphone choice stays.
        let options = crate::core::policy::RecordingOptions {
            microphone_device_id: saved.microphone_device_id.clone(),
            ..snapshot.recording.clone()
        };
        if crate::state::save_recording_options(app, &options).is_ok() {
            *saved = options;
        } else {
            problems.push("錄影選項沒有存成功。".to_string());
        }
    }
    if crate::state::save_gif_quality(app, snapshot.gif_quality).is_err() {
        problems.push("GIF 畫質沒有存成功。".to_string());
    }
    problems
}

/// What the import says when it is done. The shortcuts that were not applied
/// are listed together, each with its reason.
fn import_message(others: &[String], shortcuts: &[String]) -> String {
    if others.is_empty() && shortcuts.is_empty() {
        return format!("已匯入設定，原本的設定已備份，可以按「還原匯入前的設定」改回來。\n{KEY_NOTICE}");
    }
    let mut lines = vec!["已匯入部分設定：".to_string()];
    lines.extend(others.iter().cloned());
    if !shortcuts.is_empty() {
        lines.push("這幾個快捷鍵沒套用，原因：".to_string());
        lines.extend(shortcuts.iter().map(|problem| format!("・{problem}")));
    }
    lines.push("原本的設定已備份，可以按「還原匯入前的設定」改回來。".to_string());
    lines.join("\n")
}

/// Where imported shortcuts are assigned. Tests use a fake so they never touch
/// the user's real global shortcuts.
trait ShortcutSlots {
    fn current(&self, action: ShortcutAction) -> Option<String>;
    fn replace(&mut self, action: ShortcutAction, key: Option<&str>) -> Result<(), String>;
}

struct NativeShortcuts<'a>(&'a AppHandle);

impl ShortcutSlots for NativeShortcuts<'_> {
    fn current(&self, action: ShortcutAction) -> Option<String> {
        shortcut_settings::current(self.0, action).map(|key| key.to_string())
    }
    fn replace(&mut self, action: ShortcutAction, key: Option<&str>) -> Result<(), String> {
        shortcut_settings::replace(self.0, action, key)
    }
}

fn key_label(key: &str) -> String {
    shortcut_settings::parse(key).map(shortcut_settings::label).unwrap_or_else(|_| key.to_string())
}

fn action_label(action: ShortcutAction) -> &'static str {
    match action {
        ShortcutAction::Capture => "截圖",
        ShortcutAction::Record => "錄影",
        _ => "開啟素材庫",
    }
}

/// True when the key would be taken away from typing in every program: no
/// Ctrl, Alt or Win, and not one of the keys that never type text. F1 to F12
/// are allowed alone (decided 12/25), Escape and the media keys are not.
fn blocks_typing(shortcut: Shortcut) -> bool {
    use Code::*;
    if shortcut.mods.intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::SUPER) {
        return false;
    }
    !matches!(
        shortcut.key,
        PrintScreen
            | Pause
            | F1
            | F2
            | F3
            | F4
            | F5
            | F6
            | F7
            | F8
            | F9
            | F10
            | F11
            | F12
            | F13
            | F14
            | F15
            | F16
            | F17
            | F18
            | F19
            | F20
            | F21
            | F22
            | F23
            | F24
    )
}

/// A settings file may come from someone else, so import does not bind a
/// shortcut that blocks typing: that action keeps the key it has now. Only
/// import is limited. Keys picked on the settings page, a key the action
/// already has, and restoring the pre-import backup are left alone.
fn keep_typing_keys(slots: &impl ShortcutSlots, snapshot: &mut Snapshot) -> Vec<String> {
    let mut problems = Vec::new();
    for (action, _) in SHORTCUTS {
        let before = slots.current(action);
        let slot = snapshot.shortcut_mut(action);
        let Some(key) = slot.clone() else { continue };
        if before.as_deref() == Some(key.as_str())
            || !shortcut_settings::parse(&key).is_ok_and(blocks_typing)
        {
            continue;
        }
        let label = action_label(action);
        problems.push(match &before {
            Some(kept) => format!(
                "{} 沒有搭配 Ctrl、Alt 或 Win，會擋到打字。「{label}」還是用原本的 {}。",
                key_label(&key),
                key_label(kept)
            ),
            None => format!("{} 沒有搭配 Ctrl、Alt 或 Win，會擋到打字。「{label}」沒有套用。", key_label(&key)),
        });
        *slot = before;
    }
    problems
}

/// Assigns the imported shortcuts. A key another program holds does not cost
/// the user their working shortcut: that action keeps the key it had before.
fn apply_shortcuts(slots: &mut impl ShortcutSlots, snapshot: &Snapshot) -> Vec<String> {
    let wanted: Vec<_> = SHORTCUTS
        .iter()
        .map(|(action, name)| (*action, *name, snapshot.shortcut(*action).map(str::to_string), slots.current(*action)))
        .filter(|(_, _, key, before)| key != before)
        .collect();
    // Turn them off first, so swapping two keys between actions does not
    // collide with the old binding.
    for (action, _, _, _) in &wanted {
        let _ = slots.replace(*action, None);
    }
    let mut failed = Vec::new();
    for (action, name, key, before) in wanted {
        if let Err(error) = slots.replace(action, key.as_deref()) {
            log::warn!("[settings-transfer] shortcut {name} failed: {error}");
            failed.push((action, name, key, before));
        }
    }
    let mut problems = Vec::new();
    for (action, _, key, before) in failed {
        let label = action_label(action);
        // The old key may now belong to the other action of this app: say so,
        // it is not another program that took it
        let taken_by = before.as_deref().and_then(|before| {
            SHORTCUTS
                .iter()
                .map(|(other, _)| *other)
                .find(|other| *other != action && slots.current(*other).as_deref() == Some(before))
        });
        // The new key itself may be held by the other action, for example when
        // the import kept that action's old key because the new one blocks typing
        let key_held_by = key.as_deref().and_then(|key| {
            SHORTCUTS
                .iter()
                .map(|(other, _)| *other)
                .find(|other| *other != action && slots.current(*other).as_deref() == Some(key))
        });
        let kept = before
            .as_deref()
            .filter(|_| taken_by.is_none())
            .filter(|before| slots.replace(action, Some(*before)).is_ok());
        if let (Some(key), Some(other)) = (key.as_deref(), key_held_by) {
            problems.push(match kept {
                Some(kept) => format!(
                    "{} 已經是「{}」的快捷鍵，「{label}」沒有換，還是用原本的 {}。",
                    key_label(key),
                    action_label(other),
                    key_label(kept)
                ),
                None => format!(
                    "{} 已經是「{}」的快捷鍵，「{label}」現在沒有快捷鍵，請到「快捷鍵」分頁重新設定。",
                    key_label(key),
                    action_label(other)
                ),
            });
            continue;
        }
        problems.push(match (key, kept, taken_by) {
            (Some(key), Some(kept), _) => format!(
                "{} 可能被別的程式佔用，「{label}」沒有換，還是用原本的 {}。",
                key_label(&key),
                key_label(kept)
            ),
            (key, _, Some(other)) => format!(
                "{}「{label}」原本的 {} 已經給「{}」用了，所以「{label}」現在沒有快捷鍵，請到「快捷鍵」分頁重新設定。",
                key.map(|key| format!("{} 可能被別的程式佔用。", key_label(&key))).unwrap_or_default(),
                key_label(before.as_deref().unwrap_or_default()),
                action_label(other)
            ),
            _ => format!("「{label}」快捷鍵沒有設定成功（可能被別的程式佔用），請到「快捷鍵」分頁重新設定。"),
        });
    }
    problems
}

fn config_dir(app: &AppHandle) -> Result<PathBuf, String> {
    app.path().app_config_dir().map_err(|_| "找不到設定資料夾。".to_string())
}

fn read_limited(path: &Path) -> Result<Vec<u8>, String> {
    let size = std::fs::metadata(path).map_err(|_| "讀不到設定檔。".to_string())?.len();
    if size > MAX_FILE_BYTES {
        return Err("這個檔案太大，不是阿梓喵截的設定檔，沒有匯入。".into());
    }
    std::fs::read(path).map_err(|_| "讀不到設定檔。".to_string())
}

fn write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|_| "無法建立資料夾。".to_string())?;
    }
    // Write next to the target, then move it into place, so a failed write
    // never leaves a half-written file behind.
    let staging = path.with_extension("json.tmp");
    std::fs::write(&staging, bytes).map_err(|_| "無法寫入設定檔。".to_string())?;
    std::fs::rename(&staging, path).map_err(|_| {
        let _ = std::fs::remove_file(&staging);
        "無法寫入設定檔。".to_string()
    })
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferStatusDto {
    /// When the last pre-import backup was saved, if there is one.
    pub backup_saved_at: Option<String>,
    pub message: Option<String>,
}

fn status(app: &AppHandle, message: Option<String>) -> Result<TransferStatusDto, String> {
    let path = config_dir(app)?.join(BACKUP_FILE);
    let backup_saved_at = std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|value| value.get("exportedAt").and_then(Value::as_str).map(str::to_string));
    Ok(TransferStatusDto { backup_saved_at, message })
}

fn settings_window(window: &WebviewWindow) -> Result<(), String> {
    if window.label() != "library" {
        return Err("設定匯出匯入只能在設定頁操作。".into());
    }
    Ok(())
}

const KEY_NOTICE: &str = "上傳金鑰不會放進設定檔：換新電腦的話，請到「上傳」分頁重新貼上金鑰（這台電腦原本的金鑰不受影響）。";

#[tauri::command]
pub fn azu_settings_transfer_status(window: WebviewWindow) -> Result<TransferStatusDto, String> {
    settings_window(&window)?;
    status(window.app_handle(), None)
}

#[tauri::command]
pub async fn azu_export_settings(window: WebviewWindow) -> Result<TransferStatusDto, String> {
    use tauri_plugin_dialog::DialogExt;
    settings_window(&window)?;
    let app = window.app_handle().clone();
    let dialog_app = app.clone();
    let destination = tauri::async_runtime::spawn_blocking(move || {
        dialog_app
            .dialog()
            .file()
            .set_file_name("阿梓喵截設定.json")
            .add_filter("JSON", &["json"])
            .blocking_save_file()
            .and_then(|path| path.into_path().ok())
    })
    .await
    .map_err(|_| "打不開存檔視窗。".to_string())?;
    let Some(destination) = destination else {
        return status(&app, None);
    };
    write_file(&destination, &to_json(&current(&app))?)?;
    status(&app, Some(format!("已匯出設定。\n{KEY_NOTICE}")))
}

#[tauri::command]
pub async fn azu_import_settings(window: WebviewWindow) -> Result<TransferStatusDto, String> {
    use tauri_plugin_dialog::DialogExt;
    settings_window(&window)?;
    let app = window.app_handle().clone();
    let dialog_app = app.clone();
    let source = tauri::async_runtime::spawn_blocking(move || {
        dialog_app
            .dialog()
            .file()
            .add_filter("JSON", &["json"])
            .blocking_pick_file()
            .and_then(|path| path.into_path().ok())
    })
    .await
    .map_err(|_| "打不開選檔視窗。".to_string())?;
    let Some(source) = source else {
        return status(&app, None);
    };
    let mut snapshot = parse(&read_limited(&source)?)?;
    // Back up first; without a backup nothing is changed.
    write_file(&config_dir(&app)?.join(BACKUP_FILE), &to_json(&current(&app))?)
        .map_err(|_| "匯入前備份目前的設定失敗，沒有匯入。".to_string())?;
    let mut shortcuts = keep_typing_keys(&NativeShortcuts(&app), &mut snapshot);
    let others = apply_without_shortcuts(&app, &snapshot);
    shortcuts.extend(apply_shortcuts(&mut NativeShortcuts(&app), &snapshot));
    status(&app, Some(import_message(&others, &shortcuts)))
}

#[tauri::command]
pub fn azu_restore_settings_backup(window: WebviewWindow) -> Result<TransferStatusDto, String> {
    settings_window(&window)?;
    let app = window.app_handle();
    let path = config_dir(app)?.join(BACKUP_FILE);
    if !path.is_file() {
        return Err("沒有匯入前的備份。".into());
    }
    let snapshot = parse(&read_limited(&path)?).map_err(|_| "匯入前的備份檔壞了，沒有還原。".to_string())?;
    let problems = apply(app, &snapshot);
    let message = if problems.is_empty() {
        "已還原成匯入前的設定。".to_string()
    } else {
        format!("只還原了部分設定：\n{}", problems.join("\n"))
    };
    status(app, Some(message))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Snapshot {
        let mut snapshot = Snapshot::default();
        snapshot.language = "ja".into();
        snapshot.capture_shortcut = Some("PrintScreen".into());
        snapshot.library_shortcut = None;
        snapshot.annotation.pen_width = 7;
        snapshot.upload_hold = "30d".into();
        snapshot.upload_copy = CopyKind::Bbcode;
        snapshot.screenshot_cursor = true;
        snapshot.record_shortcut = Some("control+alt+KeyR".into());
        snapshot.recording.output_format = crate::core::policy::RecordingOutputFormat::Gif;
        snapshot.recording.highlights_clicks = true;
        snapshot.recording.gif_limit_seconds = 60;
        snapshot.recording.mp4_limit_minutes = 5;
        snapshot.gif_quality = crate::core::gif_quality::GifQuality::Low;
        snapshot
    }

    /// Fake shortcut slots: `occupied` keys belong to another program.
    struct FakeSlots {
        keys: std::collections::BTreeMap<ShortcutAction, Option<String>>,
        occupied: Vec<&'static str>,
    }

    impl FakeSlots {
        fn new(capture: Option<&str>, library: Option<&str>, occupied: &[&'static str]) -> Self {
            let record = ShortcutAction::Record.default_binding().to_string();
            let keys = [(ShortcutAction::Capture, capture), (ShortcutAction::Library, library), (ShortcutAction::Record, Some(record.as_str()))]
                .into_iter()
                .map(|(action, key)| (action, key.map(str::to_string)))
                .collect();
            Self { keys, occupied: occupied.to_vec() }
        }
        fn get(&self, action: ShortcutAction) -> Option<&str> {
            self.keys[&action].as_deref()
        }
    }

    impl ShortcutSlots for FakeSlots {
        fn current(&self, action: ShortcutAction) -> Option<String> {
            self.keys[&action].clone()
        }
        fn replace(&mut self, action: ShortcutAction, key: Option<&str>) -> Result<(), String> {
            if let Some(key) = key {
                if self.occupied.contains(&key) {
                    return Err("occupied".into());
                }
                if self.keys.iter().any(|(other, held)| *other != action && held.as_deref() == Some(key)) {
                    return Err("already assigned".into());
                }
            }
            self.keys.insert(action, key.map(str::to_string));
            Ok(())
        }
    }

    fn wanting(capture: Option<&str>, library: Option<&str>) -> Snapshot {
        let mut snapshot = Snapshot::default();
        snapshot.capture_shortcut = capture.map(str::to_string);
        snapshot.library_shortcut = library.map(str::to_string);
        snapshot
    }

    #[test]
    fn an_occupied_imported_shortcut_keeps_the_one_that_worked() {
        let mut slots = FakeSlots::new(Some("control+shift+KeyA"), Some("control+shift+alt+KeyL"), &["PrintScreen"]);
        let problems = apply_shortcuts(&mut slots, &wanting(Some("PrintScreen"), Some("control+shift+alt+KeyL")));
        assert_eq!(slots.get(ShortcutAction::Capture), Some("control+shift+KeyA"));
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("「截圖」") && problems[0].contains("Print Screen"), "{problems:?}");
        assert!(problems[0].contains("還是用原本的"), "{problems:?}");
    }

    #[test]
    fn imported_shortcuts_that_are_free_still_swap_between_actions() {
        let mut slots = FakeSlots::new(Some("F9"), Some("F10"), &[]);
        let problems = apply_shortcuts(&mut slots, &wanting(Some("F10"), Some("F9")));
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(slots.get(ShortcutAction::Capture), Some("F10"));
        assert_eq!(slots.get(ShortcutAction::Library), Some("F9"));
    }

    #[test]
    fn an_old_key_now_used_by_the_library_is_named_as_the_reason() {
        // 「截圖」的新鍵被別的程式佔用，原本的 F9 已經給了「開啟素材庫」
        let mut slots = FakeSlots::new(Some("F9"), Some("F10"), &["PrintScreen"]);
        let problems = apply_shortcuts(&mut slots, &wanting(Some("PrintScreen"), Some("F9")));
        assert_eq!(slots.get(ShortcutAction::Capture), None);
        assert_eq!(slots.get(ShortcutAction::Library), Some("F9"));
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("Print Screen 可能被別的程式佔用"), "{problems:?}");
        assert!(problems[0].contains("「截圖」原本的 F9 已經給「開啟素材庫」用了"), "{problems:?}");
        assert!(problems[0].contains("重新設定"), "{problems:?}");
        assert!(!problems[0].contains("還是用原本的"), "{problems:?}");
    }

    #[test]
    fn a_kept_key_that_the_other_action_wanted_is_named_as_the_reason() {
        // 「截圖」匯入 E（會擋打字，保留原本的 Ctrl+Shift+A），「開啟素材庫」匯入的剛好是 Ctrl+Shift+A
        let mut slots = FakeSlots::new(Some("control+shift+KeyA"), Some("control+shift+alt+KeyL"), &[]);
        let mut snapshot = wanting(Some("KeyE"), Some("control+shift+KeyA"));
        let mut problems = keep_typing_keys(&slots, &mut snapshot);
        problems.extend(apply_shortcuts(&mut slots, &snapshot));
        assert_eq!(slots.get(ShortcutAction::Capture), Some("control+shift+KeyA"));
        assert_eq!(slots.get(ShortcutAction::Library), Some("control+shift+alt+KeyL"), "keeps its own key");
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems[1].contains("已經是「截圖」的快捷鍵，「開啟素材庫」沒有換，還是用原本的"), "{problems:?}");
        assert!(!problems[1].contains("別的程式"), "{problems:?}");
    }

    #[test]
    fn the_import_lists_the_shortcuts_it_did_not_apply_together() {
        assert!(import_message(&[], &[]).starts_with("已匯入設定"));
        let message = import_message(
            &["上傳設定沒有存成功。".into()],
            &["E 沒有搭配 Ctrl、Alt 或 Win，會擋到打字。「截圖」沒有套用。".into()],
        );
        let lines: Vec<_> = message.lines().collect();
        assert_eq!(
            lines,
            [
                "已匯入部分設定：",
                "上傳設定沒有存成功。",
                "這幾個快捷鍵沒套用，原因：",
                "・E 沒有搭配 Ctrl、Alt 或 Win，會擋到打字。「截圖」沒有套用。",
                "原本的設定已備份，可以按「還原匯入前的設定」改回來。",
            ]
        );
        assert!(!import_message(&["語言沒有存成功。".into()], &[]).contains("快捷鍵沒套用"));
    }

    #[test]
    fn a_shortcut_with_nothing_to_fall_back_to_says_to_set_it_again() {
        let mut slots = FakeSlots::new(None, Some("F10"), &["PrintScreen"]);
        let problems = apply_shortcuts(&mut slots, &wanting(Some("PrintScreen"), Some("F10")));
        assert_eq!(slots.get(ShortcutAction::Capture), None);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("重新設定"), "{problems:?}");
    }

    #[test]
    fn imported_shortcuts_that_block_typing_need_ctrl_alt_or_win() {
        for key in [
            "KeyE", "Digit1", "Space", "Enter", "Backspace", "Tab", "ArrowUp", "Numpad1", "Comma",
            "Escape", "MediaPlayPause", "shift+KeyE", "shift+Digit1", "shift+Space", "shift+Enter",
        ] {
            assert!(blocks_typing(shortcut_settings::parse(key).unwrap()), "{key}");
        }
        // F1 to F12 never type text, decided 12/25 that they may be used alone
        for key in [
            "PrintScreen", "Pause", "F1", "F5", "F12", "shift+F5", "F13", "F18", "F24", "shift+PrintScreen",
            "control+KeyE", "alt+KeyE", "super+KeyE", "control+shift+KeyA", "alt+F5", "super+Space",
        ] {
            assert!(!blocks_typing(shortcut_settings::parse(key).unwrap()), "{key}");
        }
    }

    #[test]
    fn an_imported_bare_letter_keeps_the_current_shortcut() {
        let mut slots = FakeSlots::new(Some("control+shift+KeyA"), Some("control+shift+alt+KeyL"), &[]);
        let mut snapshot = wanting(Some("KeyE"), Some("control+alt+KeyM"));
        let mut problems = keep_typing_keys(&slots, &mut snapshot);
        assert_eq!(snapshot.capture_shortcut.as_deref(), Some("control+shift+KeyA"));
        assert_eq!(snapshot.library_shortcut.as_deref(), Some("control+alt+KeyM"));
        problems.extend(apply_shortcuts(&mut slots, &snapshot));
        assert_eq!(slots.get(ShortcutAction::Capture), Some("control+shift+KeyA"));
        assert_eq!(slots.get(ShortcutAction::Library), Some("control+alt+KeyM"), "the good one still applies");
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].starts_with("E 沒有搭配 Ctrl、Alt 或 Win，會擋到打字"), "{problems:?}");
        assert!(problems[0].contains("會擋到打字。「截圖」還是用原本的"), "{problems:?}");
    }

    #[test]
    fn an_imported_shift_letter_with_nothing_before_stays_off() {
        let mut slots = FakeSlots::new(Some("F9"), None, &[]);
        let mut snapshot = wanting(Some("F9"), Some("shift+KeyL"));
        let mut problems = keep_typing_keys(&slots, &mut snapshot);
        problems.extend(apply_shortcuts(&mut slots, &snapshot));
        assert_eq!(slots.get(ShortcutAction::Library), None);
        assert_eq!(slots.get(ShortcutAction::Capture), Some("F9"), "a key the action already has is not touched");
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("Shift+L") && problems[0].contains("「開啟素材庫」沒有套用"), "{problems:?}");
    }

    #[test]
    fn typing_keys_are_only_limited_on_import_not_when_reading_the_file() {
        // The pre-import backup is read with the same parser; a bare key the
        // user picked on the settings page must still restore from it.
        let file = br#"{"format":"AzuMeowSnap-settings","version":1,"settings":{"shortcuts":{"capture":"KeyE"}}}"#;
        assert_eq!(parse(file).unwrap().capture_shortcut.as_deref(), Some("KeyE"));
        let mut slots = FakeSlots::new(Some("control+shift+KeyA"), None, &[]);
        let problems = apply_shortcuts(&mut slots, &wanting(Some("KeyE"), None));
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(slots.get(ShortcutAction::Capture), Some("KeyE"));
    }

    #[test]
    fn export_round_trips_and_never_contains_the_upload_key() {
        let snapshot = sample();
        let bytes = to_json(&snapshot).unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert_eq!(parse(&bytes).unwrap(), snapshot);
        assert!(text.contains("\"format\": \"AzuMeowSnap-settings\""), "{text}");
        assert!(text.contains("\"version\": 1"));
        let lower = text.to_ascii_lowercase();
        for secret in ["azk_", "key\"", "token", "password", "credential"] {
            assert!(!lower.contains(secret), "{secret} must not be exported: {text}");
        }
    }

    #[test]
    fn broken_or_foreign_files_are_refused_in_chinese() {
        let cases: [(&[u8], &str); 8] = [
            (b"", "壞掉"),
            (b"\xff\xfe garbage", "壞掉"),
            (b"[1,2,3]", "不是阿梓喵截"),
            (br#"{"format":"AzuMeow-settings","version":1}"#, "不是阿梓喵截"),
            (br#"{"name":"some other app","settings":{}}"#, "不是阿梓喵截"),
            (br#"{"format":"AzuMeowSnap-settings"}"#, "版本號"),
            (br#"{"format":"AzuMeowSnap-settings","version":"1"}"#, "版本號"),
            (br#"{"format":"AzuMeowSnap-settings","version":2}"#, "比較新"),
        ];
        for (bytes, expected) in cases {
            let error = parse(bytes).unwrap_err();
            assert!(error.contains(expected), "{error}");
        }
    }

    #[test]
    fn a_bad_field_rejects_the_whole_file() {
        let base = |settings: &str| format!(r#"{{"format":"AzuMeowSnap-settings","version":1,"settings":{settings}}}"#);
        for (settings, expected) in [
            (r#"{"language":"klingon"}"#, "語言"),
            (r#"{"language":5}"#, "語言"),
            (r#"{"shortcuts":{"capture":"not a key ++"}}"#, "看不懂"),
            (r#"{"shortcuts":{"capture":42}}"#, "快捷鍵"),
            (r#"{"shortcuts":{"capture":"PrintScreen","library":"PrintScreen"}}"#, "同一個"),
            (r#"{"annotationAppearance":{"penWidth":"thick"}}"#, "標註樣式"),
            (r#"{"annotationAppearance":{"unknownField":1}}"#, "標註樣式"),
            (r#"{"upload":{"hold":"forever"}}"#, "保存時間"),
            (r#"{"upload":{"copy":"markdown"}}"#, "上傳後複製"),
            (r#"{"screenshotCursor":"yes"}"#, "滑鼠游標"),
            (r#"{"screenshotCursor":1}"#, "滑鼠游標"),
            (r#"{"screenshotCursor":null}"#, "滑鼠游標"),
            (r#"{"shortcuts":{"capture":"control+alt+KeyR","record":"control+alt+KeyR"}}"#, "「截圖」和「錄影」"),
            (r#"{"recording":{"outputFormat":"webm"}}"#, "錄影選項"),
            (r#"{"recording":{"gifLimitSeconds":"long"}}"#, "錄影選項"),
            (r#"{"recording":[]}"#, "錄影選項"),
            (r#"{"gifQuality":"ultra"}"#, "GIF 畫質"),
            (r#"[]"#, "內容格式"),
        ] {
            let error = parse(base(settings).as_bytes()).unwrap_err();
            assert!(error.contains(expected), "{settings}: {error}");
        }
    }

    #[test]
    fn older_files_fill_missing_fields_with_defaults() {
        let only_language = br#"{"format":"AzuMeowSnap-settings","version":1,"settings":{"language":"en"}}"#;
        let snapshot = parse(only_language).unwrap();
        assert_eq!(snapshot.language, "en");
        let defaults = Snapshot::default();
        assert_eq!(snapshot.capture_shortcut, defaults.capture_shortcut);
        assert_eq!(snapshot.annotation, defaults.annotation);
        assert_eq!(snapshot.upload_hold, "keep");
        assert_eq!(snapshot.upload_copy, CopyKind::Url);
        assert!(!snapshot.screenshot_cursor, "older files without the cursor setting mean off");
        assert_eq!(snapshot.record_shortcut, defaults.record_shortcut);
        assert_eq!(snapshot.recording, defaults.recording);
        assert_eq!((snapshot.recording.gif_limit_seconds, snapshot.recording.mp4_limit_minutes), (30, 10));
        assert_eq!(snapshot.gif_quality, crate::core::gif_quality::GifQuality::High);

        let partial = br#"{"format":"AzuMeowSnap-settings","version":1,"settings":{"annotationAppearance":{"penWidth":99},"upload":{"hold":"7d"}}}"#;
        let snapshot = parse(partial).unwrap();
        assert_eq!(snapshot.annotation.pen_width, 24, "values are clamped like saved preferences");
        assert_eq!(snapshot.annotation.shape_width, defaults.annotation.shape_width);
        assert_eq!(snapshot.upload_hold, "7d");
        assert_eq!(snapshot.upload_copy, CopyKind::Url);

        let no_settings = br#"{"format":"AzuMeowSnap-settings","version":1}"#;
        assert_eq!(parse(no_settings).unwrap(), defaults);
    }

    #[test]
    fn recording_choices_travel_but_this_computers_microphone_and_typed_keys_do_not() {
        let base = |settings: &str| format!(r#"{{"format":"AzuMeowSnap-settings","version":1,"settings":{settings}}}"#);
        let snapshot = parse(base(r#"{"recording":{"outputFormat":"mp4","capturesMicrophone":true,
            "microphoneDeviceId":"someone-elses-mic","showsKeystrokes":true,"showsCursor":false,"highlightsClicks":true,
            "gifLimitSeconds":45,"mp4LimitMinutes":30}}"#).as_bytes()).unwrap();
        assert!(snapshot.recording.captures_microphone);
        assert_eq!(snapshot.recording.microphone_device_id, None, "a device id belongs to the other computer");
        assert!(!snapshot.recording.shows_keystrokes, "key display is never remembered, so never imported");
        assert!(!snapshot.recording.highlights_clicks, "the click effect needs the pointer");
        assert_eq!(snapshot.recording.gif_limit_seconds, 30, "only the offered caps are kept");
        assert_eq!(snapshot.recording.mp4_limit_minutes, 30);
        let exported = String::from_utf8(to_json(&Snapshot {
            recording: crate::core::policy::RecordingOptions {
                microphone_device_id: Some("this-mic".into()), ..Snapshot::default().recording },
            ..Snapshot::default()
        }).unwrap()).unwrap();
        assert!(exported.contains("\"recording\""), "{exported}");
        assert!(exported.contains("\"gifQuality\": \"high\""), "{exported}");
        let record = ShortcutAction::Record.default_binding().to_string();
        assert!(exported.contains(&format!("\"record\": \"{record}\"")), "{exported}");
    }

    #[test]
    fn staged_writes_replace_the_file_whole() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("settings.json");
        write_file(&path, b"first").unwrap();
        write_file(&path, b"second").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"second");
        assert!(!path.with_extension("json.tmp").exists());
        let big = dir.path().join("big.json");
        std::fs::write(&big, vec![b' '; (MAX_FILE_BYTES + 1) as usize]).unwrap();
        assert!(read_limited(&big).unwrap_err().contains("太大"));
    }
}
