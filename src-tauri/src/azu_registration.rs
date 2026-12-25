//! AzuMeowSnap one-click registration and one-click reset (series rule).
//!
//! Register: start at login, turn off Windows' "Print Screen opens Snipping
//! Tool" (HKCU\Control Panel\Keyboard\PrintScreenKeyForSnippingEnabled = 0)
//! and bind Print Screen to capture. Before the first change the previous
//! state is written to `registration-backup.json`; reset restores exactly that
//! state. Without a backup, reset only undoes AzuMeowSnap's own parts and never
//! guesses the Windows value.
//!
//! Uninstall (`--azu-uninstall`, run by the installer's uninstaller before it
//! deletes the program): the startup entry is removed when it points at this
//! copy. When this copy made the last registration (`exe` in the backup), the
//! Windows value and the capture shortcut go back to the backup, each only
//! while it still holds the value AzuMeowSnap wrote. Another copy's
//! registration (for example the portable one) is left alone.
//!
//! 接手 ShareX（12/25）：a second button gives four more actions the Print
//! Screen combinations ShareX uses. Their previous keys go into the same
//! backup (`sharexKeys`), so reset and uninstall put them back as well.

use crate::shortcut_settings::{self, ShortcutAction};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager, WebviewWindow};

const BACKUP_FILE: &str = "registration-backup.json";
const PRINT_SCREEN: &str = "PrintScreen";
/// 接手 ShareX：the action, the key ShareX uses for it, and how to name it.
pub(crate) const SHAREX_KEYS: [(ShortcutAction, &str, &str); 4] = [
    (ShortcutAction::CaptureInstant, "control+PrintScreen", "Ctrl+Print Screen（框選後直接完成）"),
    (ShortcutAction::CaptureWindow, "alt+PrintScreen", "Alt+Print Screen（截最前面的視窗）"),
    (ShortcutAction::RecordMp4, "shift+PrintScreen", "Shift+Print Screen（錄 MP4）"),
    (ShortcutAction::RecordGif, "shift+control+PrintScreen", "Ctrl+Shift+Print Screen（錄 GIF）"),
];
/// The uninstaller runs the program with this argument.
pub const UNINSTALL_ARG: &str = "--azu-uninstall";
/// Tauri's app_config_dir is the user's config folder plus the identifier in
/// tauri.conf.json (a test checks they match).
const IDENTIFIER: &str = "io.azutools.azumeowsnap";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistrationBackup {
    pub version: u8,
    pub saved_at: String,
    pub startup_enabled: bool,
    /// `None`: the Windows value did not exist.
    pub snipping_value: Option<u32>,
    /// `None`: the capture shortcut was turned off.
    pub capture_shortcut: Option<String>,
    /// The program that made the last registration. Missing in backups saved
    /// before this field existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exe: Option<String>,
    /// 接手 ShareX：each ShareX action's key before the takeover (`None`:
    /// unbound). Missing until the takeover button was pressed once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharex_keys: Option<BTreeMap<ShortcutAction, Option<String>>>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistrationStatusDto {
    pub startup_enabled: bool,
    pub print_screen_captures: bool,
    /// 接手 ShareX：how many of the four keys AzuMeowSnap holds now.
    pub sharex_keys_claimed: usize,
    pub snipping_value: Option<u32>,
    pub backup_saved: bool,
    pub message: Option<String>,
}

fn backup_path(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_config_dir()
        .map(|dir| dir.join(BACKUP_FILE))
        .map_err(|_| "找不到設定資料夾。".to_string())
}

fn read_backup(app: &AppHandle) -> Result<Option<RegistrationBackup>, String> {
    read_backup_at(&backup_path(app)?)
}

fn read_backup_at(path: &Path) -> Result<Option<RegistrationBackup>, String> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|_| "開啟前的備份檔壞了，沒有還原。".to_string()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err("讀不到開啟前的備份檔。".into()),
    }
}

fn write_backup(app: &AppHandle, backup: &RegistrationBackup) -> Result<(), String> {
    let path = backup_path(app)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|_| "無法建立設定資料夾。".to_string())?;
    }
    crate::state::save_preference_at(&path, backup).map_err(|_| "無法寫入開啟前的備份。".to_string())
}

fn remove_backup(app: &AppHandle) -> Result<(), String> {
    match std::fs::remove_file(backup_path(app)?) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("還原完成，但刪不掉備份檔。".into()),
    }
}

fn capture_is_print_screen(app: &AppHandle) -> bool {
    shortcut_settings::current(app, ShortcutAction::Capture)
        .is_some_and(|key| key.to_string() == PRINT_SCREEN)
}

fn status(app: &AppHandle, message: Option<String>) -> Result<RegistrationStatusDto, String> {
    Ok(RegistrationStatusDto {
        startup_enabled: crate::startup_settings::azu_startup_enabled().unwrap_or(false),
        print_screen_captures: capture_is_print_screen(app)
            && shortcut_settings::is_registered(app, ShortcutAction::Capture),
        sharex_keys_claimed: SHAREX_KEYS
            .iter()
            .filter(|(action, key, _)| holds(app, *action, key))
            .count(),
        snipping_value: snipping::read()?,
        backup_saved: read_backup(app)?.is_some(),
        message,
    })
}

fn settings_window(window: &WebviewWindow) -> Result<(), String> {
    if window.label() != "library" {
        return Err("「開機啟動並使用 Print Screen 鍵」只能在設定頁操作。".into());
    }
    Ok(())
}

#[tauri::command]
pub fn azu_registration_status(window: WebviewWindow) -> Result<RegistrationStatusDto, String> {
    settings_window(&window)?;
    status(window.app_handle(), None)
}

#[tauri::command]
pub fn azu_register(window: WebviewWindow) -> Result<RegistrationStatusDto, String> {
    settings_window(&window)?;
    register(window.app_handle())
}

#[tauri::command]
pub fn azu_reset_registration(window: WebviewWindow) -> Result<RegistrationStatusDto, String> {
    settings_window(&window)?;
    reset(window.app_handle())
}

#[tauri::command]
pub fn azu_take_over_sharex_keys(window: WebviewWindow) -> Result<RegistrationStatusDto, String> {
    settings_window(&window)?;
    take_over_sharex_keys(window.app_handle())
}

/// The action has `key` and Windows gave it to AzuMeowSnap.
fn holds(app: &AppHandle, action: ShortcutAction, key: &str) -> bool {
    shortcut_settings::current(app, action).is_some_and(|current| current.to_string() == key)
        && shortcut_settings::is_registered(app, action)
}

/// What happened to one ShareX key, as one line of the message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TakeOver {
    AlreadyHeld,
    Claimed,
    /// Another AzuMeowSnap action already has this key.
    UsedHere,
    /// Windows gave the key to another program (ShareX, as a rule).
    Occupied,
}

pub(crate) fn take_over_line(name: &str, outcome: TakeOver) -> String {
    match outcome {
        TakeOver::AlreadyHeld => format!("{name}：本來就是阿梓喵截的"),
        TakeOver::Claimed => format!("{name}：已交給阿梓喵截"),
        TakeOver::UsedHere => format!("{name}：阿梓喵截的另一個動作已經用了這個鍵，請先到「快捷鍵」頁改掉那一個"),
        TakeOver::Occupied => format!("{name}：被別的程式佔用（多半是 ShareX），沒有交給阿梓喵截"),
    }
}

/// The oldest backup wins: a second press must not record AzuMeowSnap's own
/// keys as the ones to go back to. Returns whether the backup changed.
pub(crate) fn note_sharex_keys(
    backup: &mut RegistrationBackup,
    current: impl Fn(ShortcutAction) -> Option<String>,
) -> bool {
    if backup.sharex_keys.is_some() {
        return false;
    }
    backup.sharex_keys = Some(SHAREX_KEYS.iter().map(|(action, _, _)| (*action, current(*action))).collect());
    true
}

/// Which ShareX keys to put back: only those still holding the key the
/// takeover gave them (a key the user changed since is theirs now).
pub(crate) fn sharex_keys_to_restore(
    backup: &RegistrationBackup,
    current: impl Fn(ShortcutAction) -> Option<String>,
) -> Vec<(ShortcutAction, Option<String>)> {
    let Some(saved) = backup.sharex_keys.as_ref() else { return Vec::new() };
    SHAREX_KEYS
        .iter()
        .filter(|(action, key, _)| current(*action).as_deref() == Some(*key))
        .map(|(action, _, _)| (*action, saved.get(action).cloned().flatten()))
        .collect()
}

pub fn take_over_sharex_keys(app: &AppHandle) -> Result<RegistrationStatusDto, String> {
    let current = |action| shortcut_settings::current(app, action).map(|key| key.to_string());
    let existing = read_backup(app)?;
    let created = existing.is_none();
    let mut backup = match existing {
        Some(backup) => backup,
        // Same first backup as "Turn On Both", so either button can come first.
        None => RegistrationBackup {
            version: 1,
            saved_at: chrono::Local::now().to_rfc3339(),
            startup_enabled: crate::startup_settings::azu_startup_enabled()?,
            snipping_value: snipping::read()?,
            capture_shortcut: current(ShortcutAction::Capture),
            exe: std::env::current_exe().ok().map(|path| path.to_string_lossy().into_owned()),
            sharex_keys: None,
        },
    };
    if note_sharex_keys(&mut backup, current) || created {
        write_backup(app, &backup)?;
        log::info!("[registration] ShareX keys backed up {:?}", backup.sharex_keys);
    }
    let mut lines = Vec::new();
    for (action, key, name) in SHAREX_KEYS {
        let outcome = if holds(app, action, key) {
            TakeOver::AlreadyHeld
        } else {
            match shortcut_settings::replace(app, action, Some(key)) {
                Ok(()) => TakeOver::Claimed,
                Err(error) => {
                    log::warn!("[registration] {key} failed: {error}");
                    if error.contains("already assigned") { TakeOver::UsedHere } else { TakeOver::Occupied }
                }
            }
        };
        lines.push(take_over_line(name, outcome));
    }
    status(app, Some(lines.join("\n")))
}

pub fn register(app: &AppHandle) -> Result<RegistrationStatusDto, String> {
    // Keep the oldest backup: registering twice must not overwrite the real
    // pre-registration state with AzuMeowSnap's own values. Only who
    // registered last is updated (below, once Print Screen is ours).
    let here = std::env::current_exe()
        .ok()
        .map(|path| path.to_string_lossy().into_owned());
    let backup = match read_backup(app)? {
        Some(backup) => backup,
        None => {
            let backup = RegistrationBackup {
                version: 1,
                saved_at: chrono::Local::now().to_rfc3339(),
                startup_enabled: crate::startup_settings::azu_startup_enabled()?,
                snipping_value: snipping::read()?,
                capture_shortcut: shortcut_settings::current(app, ShortcutAction::Capture)
                    .map(|key| key.to_string()),
                exe: here.clone(),
                sharex_keys: None,
            };
            write_backup(app, &backup)?;
            log::info!("[registration] backup saved {backup:?}");
            backup
        }
    };

    let mut problems = Vec::new();
    match crate::startup_settings::azu_set_startup(true) {
        Ok(true) => {}
        // Written, but Windows keeps it off (turned off in Task Manager or
        // Settings → Apps → Startup). Only the user can turn it back on there.
        Ok(false) => problems.push(
            "開機啟動被 Windows 關掉了：請到 Windows「設定 → 應用程式 → 啟動」打開阿梓喵截。".to_string(),
        ),
        Err(error) => {
            log::warn!("[registration] startup failed: {error}");
            problems.push("開機啟動沒有開啟成功。".to_string());
        }
    }

    // Windows must release Print Screen before another app can claim it.
    let snipping_before = snipping::read()?;
    let mut changed_snipping = false;
    if snipping_before != Some(0) {
        snipping::write(Some(0))?;
        changed_snipping = true;
    }
    if !capture_is_print_screen(app) || !shortcut_settings::is_registered(app, ShortcutAction::Capture) {
        if let Err(error) = shortcut_settings::replace(app, ShortcutAction::Capture, Some(PRINT_SCREEN)) {
            log::warn!("[registration] Print Screen failed: {error}");
            // Leave the user with a working Print Screen: undo the Windows
            // change made just now and keep the previous capture shortcut.
            if changed_snipping {
                snipping::write(snipping_before)?;
            }
            problems.push(
                "Print Screen 鍵被別的程式佔用（例如 ShareX），沒有交給阿梓喵截。請先在那個程式取消 Print Screen，再按一次「兩個都開啟」。"
                    .to_string(),
            );
        }
    }
    // The values to undo are this copy's now, so uninstalling the other
    // copy must leave them. A failed claim was undone above: owner unchanged.
    let claimed = capture_is_print_screen(app) && shortcut_settings::is_registered(app, ShortcutAction::Capture);
    if claimed && here.is_some() && backup.exe != here {
        let updated = RegistrationBackup { exe: here, ..backup };
        if let Err(error) = write_backup(app, &updated) {
            log::warn!("[registration] recording the owner failed: {error}");
        }
    }
    let message = if problems.is_empty() {
        "已開啟：開機會自動啟動，Print Screen 鍵也交給阿梓喵截了。".to_string()
    } else {
        problems.join("\n")
    };
    status(app, Some(message))
}

pub fn reset(app: &AppHandle) -> Result<RegistrationStatusDto, String> {
    let Some(backup) = read_backup(app)? else {
        // No backup: undo only AzuMeowSnap's own parts.
        crate::startup_settings::azu_set_startup(false)?;
        if capture_is_print_screen(app) {
            shortcut_settings::replace(
                app,
                ShortcutAction::Capture,
                Some(&shortcut_settings::default_binding().to_string()),
            )?;
        }
        return status(
            app,
            Some("找不到開啟前的備份：已取消開機啟動和 Print Screen，Windows 的設定沒有動。".into()),
        );
    };
    let mut problems = Vec::new();
    let current = |action| shortcut_settings::current(app, action).map(|key| key.to_string());
    for (action, previous) in sharex_keys_to_restore(&backup, current) {
        if let Err(error) = shortcut_settings::replace(app, action, previous.as_deref()) {
            log::warn!("[registration] restoring {action:?} failed: {error}");
            if !problems.contains(&"從 ShareX 接手的快捷鍵沒有全部還原成功。") {
                problems.push("從 ShareX 接手的快捷鍵沒有全部還原成功。");
            }
        }
    }
    if let Err(error) = shortcut_settings::replace(
        app,
        ShortcutAction::Capture,
        backup.capture_shortcut.as_deref(),
    ) {
        log::warn!("[registration] restoring capture shortcut failed: {error}");
        problems.push("截圖快捷鍵沒有還原成功。");
    }
    if let Err(error) = snipping::write(backup.snipping_value) {
        log::warn!("[registration] restoring snipping value failed: {error}");
        problems.push("Windows「Print Screen 開剪取工具」的設定沒有還原成功。");
    }
    if let Err(error) = crate::startup_settings::azu_set_startup(backup.startup_enabled) {
        log::warn!("[registration] restoring startup failed: {error}");
        problems.push("開機啟動沒有還原成功。");
    }
    if problems.is_empty() {
        remove_backup(app)?;
        status(app, Some("已改回開啟前的樣子。".into()))
    } else {
        // Keep the backup so the user can try again.
        status(app, Some(problems.join("\n")))
    }
}

/// What uninstalling needs from Windows; the tests use a fake one.
pub(crate) trait UninstallHost {
    fn exe(&self) -> Result<PathBuf, String>;
    /// The program the startup entry runs, if it is one this app wrote.
    fn startup_exe(&self) -> Result<Option<PathBuf>, String>;
    fn remove_startup(&self) -> Result<(), String>;
    fn snipping_read(&self) -> Result<Option<u32>, String>;
    fn snipping_write(&self, value: Option<u32>) -> Result<(), String>;
}

/// Same file under two spellings (case, slashes, `\\?\`). When one of them is
/// gone, compare the text without case.
fn same_file(a: &Path, b: &Path) -> bool {
    if let (Ok(x), Ok(y)) = (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        return x == y;
    }
    let norm = |p: &Path| p.to_string_lossy().replace('/', "\\").to_lowercase();
    norm(a) == norm(b)
}

/// Uninstall with the settings in `dir`. Errors keep the backup, so the
/// remaining copy (or a reinstall) can still reset.
pub(crate) fn uninstall_at(dir: &Path, host: &impl UninstallHost) -> Result<(), String> {
    let backup_file = dir.join(BACKUP_FILE);
    let exe = host.exe()?;
    let mut problems = Vec::new();
    // Each check fails on its own: the startup entry can still go with a
    // damaged backup, and an explicit owner can still restore without it.
    let startup_here = match host.startup_exe() {
        Ok(path) => path.is_some_and(|path| same_file(&path, &exe)),
        Err(error) => {
            problems.push(format!("startup: {error}"));
            false
        }
    };
    let backup = match read_backup_at(&backup_file) {
        Ok(backup) => backup,
        Err(error) => {
            problems.push(format!("backup: {error}"));
            None
        }
    };
    let owner = match backup.as_ref().and_then(|backup| backup.exe.as_deref()) {
        Some(registered) => same_file(Path::new(registered), &exe),
        // Older backups do not say who registered: the startup entry does.
        None => startup_here,
    };
    // Record that evidence before the startup entry goes, so a failed restore can be retried.
    if let (true, Some(old)) = (owner, &backup) {
        if old.exe.is_none() {
            let named = RegistrationBackup { exe: Some(exe.to_string_lossy().into_owned()), ..old.clone() };
            if let Err(error) = crate::state::save_preference_at(&backup_file, &named) {
                problems.push(format!("backup: {error}"));
            }
        }
    }
    if startup_here {
        if let Err(error) = host.remove_startup() {
            problems.push(format!("startup: {error}"));
        }
    }
    if let (true, Some(backup)) = (owner, &backup) {
        // Only undo what AzuMeowSnap wrote: Print Screen given away (0), and
        // the capture shortcut set to Print Screen.
        match host.snipping_read() {
            Ok(Some(0)) if backup.snipping_value != Some(0) => {
                if let Err(error) = host.snipping_write(backup.snipping_value) {
                    problems.push(format!("snipping: {error}"));
                }
            }
            Ok(_) => {}
            Err(error) => problems.push(format!("snipping: {error}")),
        }
        if backup.capture_shortcut.as_deref() != Some(PRINT_SCREEN) {
            if let Err(error) = shortcut_settings::restore_capture_in_dir(
                dir,
                PRINT_SCREEN,
                backup.capture_shortcut.as_deref(),
            ) {
                problems.push(format!("shortcut: {error}"));
            }
        }
        // 接手 ShareX：the same rule for the four ShareX keys.
        if let Some(saved) = backup.sharex_keys.as_ref() {
            for (action, key, _) in SHAREX_KEYS {
                let previous = saved.get(&action).cloned().flatten();
                if previous.as_deref() == Some(key) {
                    continue;
                }
                if let Err(error) = shortcut_settings::restore_action_in_dir(dir, action, key, previous.as_deref()) {
                    problems.push(format!("shortcut {action:?}: {error}"));
                }
            }
        }
        if problems.is_empty() {
            match std::fs::remove_file(&backup_file) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => problems.push(format!("backup: {error}")),
            }
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("; "))
    }
}

#[cfg(windows)]
struct WindowsHost;

#[cfg(windows)]
impl UninstallHost for WindowsHost {
    fn exe(&self) -> Result<PathBuf, String> {
        std::env::current_exe().map_err(|error| error.to_string())
    }
    fn startup_exe(&self) -> Result<Option<PathBuf>, String> {
        crate::startup_settings::azu_startup_exe()
    }
    fn remove_startup(&self) -> Result<(), String> {
        crate::startup_settings::azu_set_startup(false).map(|_| ())
    }
    fn snipping_read(&self) -> Result<Option<u32>, String> {
        snipping::read()
    }
    fn snipping_write(&self, value: Option<u32>) -> Result<(), String> {
        snipping::write(value)
    }
}

/// `--azu-uninstall`: no window, no error report; the uninstaller only looks
/// at the exit code.
#[cfg(windows)]
pub fn azu_uninstall() -> Result<(), String> {
    let dir = dirs::config_dir()
        .ok_or_else(|| "no config folder".to_string())?
        .join(IDENTIFIER);
    uninstall_at(&dir, &WindowsHost)
}

#[cfg(windows)]
mod snipping {
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS};
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteKeyValueW, RegGetValueW, RegSetValueExW, HKEY,
        HKEY_CURRENT_USER, KEY_SET_VALUE, REG_DWORD, REG_OPTION_NON_VOLATILE, RRF_RT_REG_DWORD,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
    };

    const KEY: PCWSTR = w!("Control Panel\\Keyboard");
    const VALUE: PCWSTR = w!("PrintScreenKeyForSnippingEnabled");

    pub fn read() -> Result<Option<u32>, String> {
        let mut data = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        let result = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                KEY,
                VALUE,
                RRF_RT_REG_DWORD,
                None,
                Some((&mut data as *mut u32).cast()),
                Some(&mut size),
            )
        };
        if result == ERROR_FILE_NOT_FOUND || result == ERROR_PATH_NOT_FOUND {
            return Ok(None);
        }
        if result != ERROR_SUCCESS {
            return Err(format!("讀不到 Windows Print Screen 設定（{result:?}）。"));
        }
        Ok(Some(data))
    }

    pub fn write(value: Option<u32>) -> Result<(), String> {
        match value {
            None => {
                let result = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, KEY, VALUE) };
                if result != ERROR_SUCCESS
                    && result != ERROR_FILE_NOT_FOUND
                    && result != ERROR_PATH_NOT_FOUND
                {
                    return Err(format!("無法還原 Windows Print Screen 設定（{result:?}）。"));
                }
            }
            Some(data) => {
                let mut key = HKEY::default();
                let result = unsafe {
                    RegCreateKeyExW(
                        HKEY_CURRENT_USER,
                        KEY,
                        None,
                        PCWSTR::null(),
                        REG_OPTION_NON_VOLATILE,
                        KEY_SET_VALUE,
                        None,
                        &mut key,
                        None,
                    )
                };
                if result != ERROR_SUCCESS {
                    return Err(format!("無法開啟 Windows 鍵盤設定（{result:?}）。"));
                }
                let bytes = data.to_le_bytes();
                let result = unsafe { RegSetValueExW(key, VALUE, None, REG_DWORD, Some(&bytes)) };
                unsafe {
                    let _ = RegCloseKey(key);
                }
                if result != ERROR_SUCCESS {
                    return Err(format!("無法寫入 Windows Print Screen 設定（{result:?}）。"));
                }
            }
        }
        // Tell the shell the keyboard setting changed.
        unsafe {
            let _ = SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                windows::Win32::Foundation::WPARAM(0),
                windows::Win32::Foundation::LPARAM(w!("Keyboard").as_ptr() as isize),
                SMTO_ABORTIFHUNG,
                2000,
                None,
            );
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod snipping {
    pub fn read() -> Result<Option<u32>, String> {
        Ok(None)
    }
    pub fn write(_value: Option<u32>) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_round_trips_absent_values() {
        let backup = RegistrationBackup {
            version: 1,
            saved_at: "2026-12-24T10:00:00+08:00".into(),
            startup_enabled: false,
            snipping_value: None,
            capture_shortcut: Some("shift+control+KeyA".into()),
            exe: None,
            sharex_keys: None,
        };
        let json = serde_json::to_string(&backup).unwrap();
        assert!(json.contains("\"snippingValue\":null"));
        assert!(!json.contains("exe"));
        assert_eq!(serde_json::from_str::<RegistrationBackup>(&json).unwrap(), backup);
    }

    use std::cell::RefCell;

    struct Fake {
        exe: PathBuf,
        startup: RefCell<Option<PathBuf>>,
        snipping: RefCell<Option<u32>>,
        fail_snipping: bool,
    }
    impl UninstallHost for Fake {
        fn exe(&self) -> Result<PathBuf, String> {
            Ok(self.exe.clone())
        }
        fn startup_exe(&self) -> Result<Option<PathBuf>, String> {
            Ok(self.startup.borrow().clone())
        }
        fn remove_startup(&self) -> Result<(), String> {
            *self.startup.borrow_mut() = None;
            Ok(())
        }
        fn snipping_read(&self) -> Result<Option<u32>, String> {
            Ok(*self.snipping.borrow())
        }
        fn snipping_write(&self, value: Option<u32>) -> Result<(), String> {
            if self.fail_snipping {
                return Err("denied".into());
            }
            *self.snipping.borrow_mut() = value;
            Ok(())
        }
    }

    const INSTALLED: &str = r"C:\Users\someone\AppData\Local\Programs\AzuMeowSnap\AzuMeowSnap.exe";
    const PORTABLE: &str = r"D:\portable\AzuMeowSnap.exe";

    fn setup(name: &str, backup_exe: Option<&str>, startup: Option<&str>) -> (PathBuf, Fake) {
        let dir = std::env::temp_dir().join(format!("azusnap_uninstall_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("shortcuts.json"),
            r#"{"version":1,"bindings":{"capture":"PrintScreen"}}"#,
        )
        .unwrap();
        if let Some(exe) = backup_exe {
            let backup = RegistrationBackup {
                version: 1,
                saved_at: "2026-12-25T10:00:00+08:00".into(),
                startup_enabled: false,
                snipping_value: None,
                capture_shortcut: Some("shift+control+KeyA".into()),
                exe: (!exe.is_empty()).then(|| exe.to_string()),
                sharex_keys: None,
            };
            std::fs::write(dir.join(BACKUP_FILE), serde_json::to_vec(&backup).unwrap()).unwrap();
        }
        let fake = Fake {
            exe: PathBuf::from(INSTALLED),
            startup: RefCell::new(startup.map(PathBuf::from)),
            snipping: RefCell::new(Some(0)),
            fail_snipping: false,
        };
        (dir, fake)
    }

    fn capture(dir: &Path) -> String {
        let text = std::fs::read_to_string(dir.join("shortcuts.json")).unwrap();
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        json["bindings"]["capture"].as_str().unwrap_or("").to_string()
    }

    /// Nothing registered by this copy: nothing changes, even with Print
    /// Screen given away by someone else (for example ShareX).
    #[test]
    fn uninstall_leaves_what_it_did_not_register() {
        let (dir, fake) = setup("none", None, Some(PORTABLE));
        uninstall_at(&dir, &fake).unwrap();
        assert_eq!(*fake.startup.borrow(), Some(PathBuf::from(PORTABLE)));
        assert_eq!(*fake.snipping.borrow(), Some(0));
        assert_eq!(capture(&dir), "PrintScreen");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// No backup: only this copy's startup entry goes; the Windows value is
    /// never guessed.
    #[test]
    fn uninstall_without_backup_only_removes_its_startup() {
        let (dir, fake) = setup("nobackup", None, Some(INSTALLED));
        uninstall_at(&dir, &fake).unwrap();
        assert_eq!(*fake.startup.borrow(), None);
        assert_eq!(*fake.snipping.borrow(), Some(0));
        assert_eq!(capture(&dir), "PrintScreen");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// This copy registered last: everything goes back and the backup is
    /// removed. An older backup without `exe` is judged by the startup entry.
    #[test]
    fn uninstall_restores_its_own_registration() {
        for (name, exe) in [("own", INSTALLED), ("old", "")] {
            let (dir, fake) = setup(name, Some(exe), Some(INSTALLED));
            uninstall_at(&dir, &fake).unwrap();
            assert_eq!(*fake.startup.borrow(), None, "{name}");
            assert_eq!(*fake.snipping.borrow(), None, "{name}");
            assert_eq!(capture(&dir), "shift+control+KeyA", "{name}");
            assert!(!dir.join(BACKUP_FILE).exists(), "{name}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// The portable copy registered last: only this copy's own startup entry
    /// goes; its Print Screen and backup stay for the portable copy.
    #[test]
    fn uninstall_keeps_the_other_copys_registration() {
        let (dir, fake) = setup("other", Some(PORTABLE), Some(INSTALLED));
        uninstall_at(&dir, &fake).unwrap();
        assert_eq!(*fake.startup.borrow(), None);
        assert_eq!(*fake.snipping.borrow(), Some(0));
        assert_eq!(capture(&dir), "PrintScreen");
        assert!(dir.join(BACKUP_FILE).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Values the user changed after registering are not ours any more.
    #[test]
    fn uninstall_keeps_values_changed_since() {
        let (dir, fake) = setup("changed", Some(INSTALLED), None);
        *fake.snipping.borrow_mut() = Some(1);
        std::fs::write(
            dir.join("shortcuts.json"),
            r#"{"version":1,"bindings":{"capture":"shift+control+KeyQ"}}"#,
        )
        .unwrap();
        uninstall_at(&dir, &fake).unwrap();
        assert_eq!(*fake.snipping.borrow(), Some(1));
        assert_eq!(capture(&dir), "shift+control+KeyQ");
        assert!(!dir.join(BACKUP_FILE).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A failed restore is reported and keeps the backup for another try. An
    /// older backup gets the owner written in first, so the retry still knows
    /// once the startup entry is gone.
    #[test]
    fn uninstall_failure_keeps_the_backup() {
        for (name, exe) in [("fail", INSTALLED), ("failold", "")] {
            let (dir, mut fake) = setup(name, Some(exe), Some(INSTALLED));
            fake.fail_snipping = true;
            assert!(uninstall_at(&dir, &fake).is_err(), "{name}");
            assert!(dir.join(BACKUP_FILE).exists(), "{name}");
            assert_eq!(*fake.snipping.borrow(), Some(0), "{name}");
            assert_eq!(*fake.startup.borrow(), None, "{name}");
            fake.fail_snipping = false;
            uninstall_at(&dir, &fake).unwrap();
            assert_eq!(*fake.snipping.borrow(), None, "{name}");
            assert!(!dir.join(BACKUP_FILE).exists(), "{name}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// A damaged backup is not guessed at and stays; this copy's startup entry
    /// still goes.
    #[test]
    fn uninstall_with_a_damaged_backup_only_removes_its_startup() {
        let (dir, fake) = setup("damaged", None, Some(INSTALLED));
        std::fs::write(dir.join(BACKUP_FILE), b"{not json").unwrap();
        assert!(uninstall_at(&dir, &fake).is_err());
        assert_eq!(*fake.startup.borrow(), None);
        assert_eq!(*fake.snipping.borrow(), Some(0));
        assert_eq!(std::fs::read(dir.join(BACKUP_FILE)).unwrap(), b"{not json");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The startup entry spelled differently (case, slashes) is still this copy's.
    #[test]
    fn uninstall_sees_its_startup_under_another_spelling() {
        let other = INSTALLED.to_uppercase().replace('\\', "/");
        let (dir, fake) = setup("spelling", None, Some(other.as_str()));
        uninstall_at(&dir, &fake).unwrap();
        assert_eq!(*fake.startup.borrow(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn same_file_sees_through_spellings() {
        assert!(same_file(Path::new(INSTALLED), Path::new(&INSTALLED.to_uppercase().replace('\\', "/"))));
        assert!(!same_file(Path::new(INSTALLED), Path::new(PORTABLE)));
    }

    /// The installer (installer/AzuMeowSnap.iss): per user, fixed folder, fixed
    /// AppId, waits for a running copy, writes no registry values of its own,
    /// and runs `--azu-uninstall` before deleting the program.
    #[test]
    fn installer_is_per_user_and_undoes_the_registration() {
        let script = include_str!("../installer/AzuMeowSnap.iss");
        let mut sections: std::collections::BTreeMap<String, Vec<String>> = Default::default();
        let mut section = String::new();
        for line in script.lines().map(|l| l.trim_start_matches('\u{feff}').trim()) {
            if line.is_empty() || line.starts_with(';') || line.starts_with("//") {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') && !line.contains(' ') {
                section = line.to_ascii_lowercase();
                continue;
            }
            sections.entry(section.clone()).or_default().push(line.to_string());
        }
        let lines = |name: &str| sections.get(name).cloned().unwrap_or_default();
        let setting = |name: &str| {
            lines("[setup]")
                .iter()
                .find_map(|l| l.strip_prefix(name)?.strip_prefix('=').map(str::to_string))
        };
        assert_eq!(setting("PrivilegesRequired").as_deref(), Some("lowest"));
        assert_eq!(setting("PrivilegesRequiredOverridesAllowed"), None);
        assert_eq!(setting("UsePreviousAppDir").as_deref(), Some("no"));
        assert_eq!(setting("DefaultDirName").as_deref(), Some(r"{localappdata}\Programs\AzuMeowSnap"));
        assert_eq!(setting("AppId").as_deref(), Some("{{1E363F2C-2306-4E77-9CAB-710DB86891EB}"));
        assert_eq!(setting("AppMutex"), Some(format!("{IDENTIFIER}-sim")));
        // Startup and Print Screen belong to the app's one-click setup.
        assert!(lines("[registry]").is_empty());
        let code = lines("[code]").join("\n");
        assert!(code.contains("function PrepareToInstall"));
        let step = code.split("procedure CurUninstallStepChanged").nth(1).unwrap();
        assert!(step.contains("CurUninstallStep <> usUninstall"));
        assert!(step.contains(&format!("'{UNINSTALL_ARG}'")));
        assert!(step.contains("(Code <> 0)"));
        // Unfinished one-click update: cleared only after a successful install, and on uninstall.
        let post = code.split("procedure CurStepChanged").nth(1).expect("install step");
        assert!(post.contains("ssPostInstall") && post.contains(r"DelTree(ExpandConstant('{app}\.azu-update'), True, True, True)"));
        assert!(lines("[installdelete]").is_empty());
        let update = r#"Type: filesandordirs; Name: "{app}\.azu-update""#.to_string();
        assert!(lines("[uninstalldelete]").contains(&update));
    }

    fn sharex_backup(keys: Option<BTreeMap<ShortcutAction, Option<String>>>) -> RegistrationBackup {
        RegistrationBackup {
            version: 1,
            saved_at: "2026-12-25T10:00:00+08:00".into(),
            startup_enabled: false,
            snipping_value: None,
            capture_shortcut: Some("PrintScreen".into()),
            exe: Some(INSTALLED.into()),
            sharex_keys: keys,
        }
    }

    /// 接手 ShareX：older backups have no ShareX keys; a takeover adds them once.
    #[test]
    fn sharex_keys_are_noted_once_and_old_backups_still_read() {
        let old = r#"{"version":1,"savedAt":"x","startupEnabled":true,"snippingValue":null,"captureShortcut":null}"#;
        assert_eq!(serde_json::from_str::<RegistrationBackup>(old).unwrap().sharex_keys, None);
        let mut backup = sharex_backup(None);
        let before = |action| (action == ShortcutAction::CaptureWindow).then(|| "F7".to_string());
        assert!(note_sharex_keys(&mut backup, before));
        let saved = backup.sharex_keys.clone().unwrap();
        assert_eq!(saved.len(), 4);
        assert_eq!(saved[&ShortcutAction::CaptureWindow].as_deref(), Some("F7"));
        assert_eq!(saved[&ShortcutAction::RecordGif], None);
        // A second press must not save AzuMeowSnap's own keys as the old ones.
        let after = |action| SHAREX_KEYS.iter().find(|(a, _, _)| *a == action).map(|(_, key, _)| key.to_string());
        assert!(!note_sharex_keys(&mut backup, after));
        assert_eq!(backup.sharex_keys.as_ref(), Some(&saved));
        let json = serde_json::to_string(&backup).unwrap();
        assert!(json.contains(r#""sharexKeys":{"captureInstant":null,"captureWindow":"F7""#), "{json}");
        assert_eq!(serde_json::from_str::<RegistrationBackup>(&json).unwrap(), backup);
    }

    #[test]
    fn sharex_keys_go_back_only_while_they_hold_the_takeover_key() {
        let saved = SHAREX_KEYS.iter().map(|(action, _, _)| (*action, None)).collect::<BTreeMap<_, _>>();
        let mut saved = saved;
        saved.insert(ShortcutAction::CaptureWindow, Some("F7".into()));
        let backup = sharex_backup(Some(saved));
        // The user moved Record MP4 to F8 since: that one is theirs now.
        let now = |action| match action {
            ShortcutAction::RecordMp4 => Some("F8".to_string()),
            other => SHAREX_KEYS.iter().find(|(a, _, _)| *a == other).map(|(_, key, _)| key.to_string()),
        };
        assert_eq!(sharex_keys_to_restore(&backup, now), vec![
            (ShortcutAction::CaptureInstant, None),
            (ShortcutAction::CaptureWindow, Some("F7".into())),
            (ShortcutAction::RecordGif, None),
        ]);
        assert!(sharex_keys_to_restore(&sharex_backup(None), now).is_empty());
    }

    #[test]
    fn each_sharex_key_says_what_happened() {
        let name = SHAREX_KEYS[3].2;
        assert_eq!(name, "Ctrl+Shift+Print Screen（錄 GIF）");
        assert!(take_over_line(name, TakeOver::Occupied).contains("ShareX"));
        assert!(take_over_line(name, TakeOver::Claimed).ends_with("已交給阿梓喵截"));
        assert!(take_over_line(name, TakeOver::UsedHere).contains("「快捷鍵」頁"));
        assert!(take_over_line(name, TakeOver::AlreadyHeld).starts_with(name));
        // The keys are the ones shortcuts.json stores, so the comparison holds.
        for (_, key, _) in SHAREX_KEYS {
            assert_eq!(shortcut_settings::parse(key).unwrap().to_string(), key);
        }
    }

    /// Uninstall puts the ShareX keys back too, unless the user changed one.
    #[test]
    fn uninstall_restores_the_sharex_keys() {
        let (dir, fake) = setup("sharex", None, Some(INSTALLED));
        let mut saved = SHAREX_KEYS.iter().map(|(action, _, _)| (*action, None)).collect::<BTreeMap<_, _>>();
        saved.insert(ShortcutAction::CaptureWindow, Some("F7".into()));
        std::fs::write(dir.join(BACKUP_FILE), serde_json::to_vec(&sharex_backup(Some(saved))).unwrap()).unwrap();
        std::fs::write(
            dir.join("shortcuts.json"),
            r#"{"version":1,"bindings":{"capture":"PrintScreen","captureInstant":"control+PrintScreen","captureWindow":"alt+PrintScreen","recordMp4":"F8","recordGif":"shift+control+PrintScreen"}}"#,
        )
        .unwrap();
        uninstall_at(&dir, &fake).unwrap();
        let text = std::fs::read_to_string(dir.join("shortcuts.json")).unwrap();
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(json["bindings"]["captureInstant"], serde_json::Value::Null);
        assert_eq!(json["bindings"]["captureWindow"], "F7");
        assert_eq!(json["bindings"]["recordMp4"], "F8", "changed by the user since");
        assert_eq!(json["bindings"]["recordGif"], serde_json::Value::Null);
        assert!(!dir.join(BACKUP_FILE).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn config_folder_matches_tauri() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(conf["identifier"], IDENTIFIER);
    }
}
