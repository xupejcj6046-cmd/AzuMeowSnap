//! AzuMeowSnap one-click registration and one-click reset (series rule).
//!
//! Register: start at login, turn off Windows' "Print Screen opens Snipping
//! Tool" (HKCU\Control Panel\Keyboard\PrintScreenKeyForSnippingEnabled = 0)
//! and bind Print Screen to capture. Before the first change the previous
//! state is written to `registration-backup.json`; reset restores exactly that
//! state. Without a backup, reset only undoes AzuMeowSnap's own parts and never
//! guesses the Windows value.

use crate::shortcut_settings::{self, ShortcutAction};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tauri::{AppHandle, Manager, WebviewWindow};

const BACKUP_FILE: &str = "registration-backup.json";
const PRINT_SCREEN: &str = "PrintScreen";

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
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistrationStatusDto {
    pub startup_enabled: bool,
    pub print_screen_captures: bool,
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
    let path = backup_path(app)?;
    match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|_| "登記前的備份檔壞了，沒有還原。".to_string()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err("讀不到登記前的備份檔。".into()),
    }
}

fn write_backup(app: &AppHandle, backup: &RegistrationBackup) -> Result<(), String> {
    let path = backup_path(app)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|_| "無法建立設定資料夾。".to_string())?;
    }
    crate::state::save_preference_at(&path, backup).map_err(|_| "無法寫入登記前的備份。".to_string())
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
        snipping_value: snipping::read()?,
        backup_saved: read_backup(app)?.is_some(),
        message,
    })
}

fn settings_window(window: &WebviewWindow) -> Result<(), String> {
    if window.label() != "library" {
        return Err("一鍵登記只能在設定頁操作。".into());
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

pub fn register(app: &AppHandle) -> Result<RegistrationStatusDto, String> {
    // Keep the oldest backup: registering twice must not overwrite the real
    // pre-registration state with AzuMeowSnap's own values.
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
            problems.push("開機啟動沒有登記成功。".to_string());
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
                "Print Screen 鍵被別的程式佔用（例如 ShareX），沒有交給阿梓喵截。請先在那個程式取消 Print Screen，再按一次「一鍵登記」。"
                    .to_string(),
            );
        }
    }
    let _ = backup;
    let message = if problems.is_empty() {
        "已登記：開機啟動、Print Screen 鍵交給阿梓喵截。".to_string()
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
            Some("沒有登記前的備份：已取消開機啟動和 Print Screen，Windows 的設定沒有動。".into()),
        );
    };
    let mut problems = Vec::new();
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
        status(app, Some("已還原成登記前的狀態。".into()))
    } else {
        // Keep the backup so the user can try again.
        status(app, Some(problems.join("\n")))
    }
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
        };
        let json = serde_json::to_string(&backup).unwrap();
        assert!(json.contains("\"snippingValue\":null"));
        assert_eq!(serde_json::from_str::<RegistrationBackup>(&json).unwrap(), backup);
    }
}
