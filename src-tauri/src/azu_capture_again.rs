//! 重截上次的區域（12/29）：用上次在選範圍畫面框好的那一塊，再截一次，
//! 不出選範圍畫面。存檔、複製、跳通知跟按 Enter 完成一樣（共用
//! `save_window_capture`）。
//!
//! 還沒框過、螢幕換了、解析度或縮放或排列變了、那一塊超出螢幕、截圖失敗，
//! 都改開一般的選範圍畫面，提示列先說原因，按鍵不會沒反應。
//!
//! 記的格式跟「照上次的範圍錄」一樣（`LastRecordingArea`），另存一個檔；
//! 不放進設定匯出匯入：換一台電腦螢幕就不一樣了。

use tauri::{AppHandle, Manager};

use crate::azu_record_again::{parse, still_matches, LastRecordingArea as LastArea};
use crate::capture::DisplayIdentity;
use crate::state::AppState;

/// 介面字典的英文句（src/i18n/*.json），選範圍畫面的提示列會翻譯。
pub const NOTHING_SAVED: &str = "No area from last time yet. Choose one now, and next time it is captured right away.";
pub const LAYOUT_CHANGED: &str = "The screen layout changed. Please choose the area again.";
pub const CAPTURE_FAILED: &str = "Couldn't capture the area from last time. Please choose it again.";

fn path(app: &AppHandle) -> std::path::PathBuf {
    app.path()
        .app_config_dir()
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("azu-last-capture-area.json")
}

fn load(app: &AppHandle) -> Option<LastArea> {
    parse(std::fs::read(path(app)).ok().as_deref())
}

/// 截圖在選範圍畫面完成時記下那一塊。寫不進去只記在紀錄檔，不影響這次截圖。
pub fn save(app: &AppHandle, area: &LastArea) {
    if !area.is_sane() {
        return;
    }
    if let Err(error) = crate::state::save_preference_at(&path(app), area) {
        log::warn!("capture again: could not remember the area: {error}");
    }
}

/// 按下之後要做什麼。純函式，給測試用。
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Plan {
    /// 直接截這一塊（螢幕像素：左、上、寬、高）。
    Capture((u32, u32, u32, u32)),
    /// 開一般框選，提示列先說這句。
    Choose(&'static str),
}

pub(crate) fn plan(saved: Option<&LastArea>, current: Option<&[DisplayIdentity]>) -> Plan {
    let Some(saved) = saved else {
        return Plan::Choose(NOTHING_SAVED);
    };
    if !current.is_some_and(|current| still_matches(saved, current)) {
        return Plan::Choose(LAYOUT_CHANGED);
    }
    match pixel_area(saved) {
        Some(area) => Plan::Capture(area),
        None => Plan::Choose(LAYOUT_CHANGED),
    }
}

/// 記下的範圍（點）換成那個螢幕上的像素；超出螢幕或太小就是 None。
pub(crate) fn pixel_area(saved: &LastArea) -> Option<(u32, u32, u32, u32)> {
    if !saved.is_sane() {
        return None;
    }
    let scale_x = f64::from(saved.physical_width) / saved.screen_width;
    let scale_y = f64::from(saved.physical_height) / saved.screen_height;
    let left = (saved.x * scale_x).round();
    let top = (saved.y * scale_y).round();
    // `is_sane` 已經擋掉超出螢幕的範圍；這裡只把換算的小數誤差收回螢幕邊。
    let right = ((saved.x + saved.width) * scale_x).round().min(f64::from(saved.physical_width));
    let bottom = ((saved.y + saved.height) * scale_y).round().min(f64::from(saved.physical_height));
    if left < 0.0 || top < 0.0 || right - left < 2.0 || bottom - top < 2.0 {
        return None;
    }
    Some((left as u32, top as u32, (right - left) as u32, (bottom - top) as u32))
}

pub(crate) fn schedule(app: &AppHandle, source: &'static str) {
    let Some(state) = app.try_state::<AppState>() else {
        log::warn!("[{source}] capture again ignored before app state was ready");
        return;
    };
    let capture_open = state.capture.lock().unwrap().session.is_some();
    let scroll_active = crate::scroll_capture::ensure_idle(app).is_err();
    if !crate::azu_window_capture::may_start(capture_open, scroll_active) {
        log::info!("[{source}] capture again ignored while another capture is open");
        return;
    }
    // 跟選範圍畫面同一道門：還在截的時候再按一次會併進這一次。
    let Some(permit) = state.capture_schedule.try_begin() else {
        log::debug!("[{source}] capture again coalesced with pending request");
        return;
    };
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("azu-capture-again".into())
        .spawn(move || {
            // 先放掉門，再開選範圍畫面（它要拿同一道門）。
            let notice = {
                let _permit = permit;
                capture_or_reason(&app, source)
            };
            if let Some(notice) = notice {
                crate::schedule_capture_with_notice(&app, source, notice);
            }
        });
    if let Err(error) = spawned {
        log::warn!("[{source}] could not start capture again: {error}");
    }
}

/// `None`：已經截好、存好、複製好。`Some(原因)`：要改開一般框選。
fn capture_or_reason(app: &AppHandle, source: &'static str) -> Option<&'static str> {
    let saved = load(app);
    let current = current_identities();
    let area = match plan(saved.as_ref(), current.as_deref()) {
        Plan::Capture(area) => area,
        Plan::Choose(notice) => {
            log::info!("[{source}] capture again: choosing an area ({notice})");
            return Some(notice);
        }
    };
    let saved = saved?;
    match capture_and_save(app, &saved, area) {
        Ok(()) => {
            log::info!("[{source}] capture again saved {}x{}", area.2, area.3);
            None
        }
        Err(error) => {
            log::warn!("[{source}] capture again failed: {error}");
            Some(CAPTURE_FAILED)
        }
    }
}

#[cfg(windows)]
fn current_identities() -> Option<Vec<DisplayIdentity>> {
    crate::capture::windows::current_display_identities().ok()
}

#[cfg(not(windows))]
fn current_identities() -> Option<Vec<DisplayIdentity>> {
    // 其他系統不這樣認螢幕；一律重新框。
    None
}

#[cfg(windows)]
fn capture_and_save(app: &AppHandle, saved: &LastArea, area: (u32, u32, u32, u32)) -> Result<(), String> {
    let png = crate::capture::current::capture_display_area(&saved.identity(), area)
        .map_err(|error| format!("Could not capture the area: {error}"))?;
    let title = crate::platform::frontmost_application().and_then(|(_, name)| name);
    let center_x = f64::from(saved.physical_x) + f64::from(area.0) + f64::from(area.2) / 2.0;
    let center_y = f64::from(saved.physical_y) + f64::from(area.1) + f64::from(area.3) / 2.0;
    let monitor = app.monitor_from_point(center_x, center_y).ok().flatten();
    crate::commands::save_window_capture(app, &png, (area.2, area.3), title, monitor)
}

#[cfg(not(windows))]
fn capture_and_save(_app: &AppHandle, _saved: &LastArea, _area: (u32, u32, u32, u32)) -> Result<(), String> {
    Err("Capturing the same area again is only available on Windows.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::geometry::Rect;

    fn identity(name: &str, width: u32, height: u32, scale: f64) -> DisplayIdentity {
        DisplayIdentity { device_name: name.into(), physical_x: 0, physical_y: 0,
            physical_width: width, physical_height: height, scale_factor: scale }
    }

    /// 2880×1620、150% 的螢幕（1920×1080 點），框在 (100, 50) 大小 640×360 點。
    fn saved() -> LastArea {
        LastArea::new(&identity(r"\\.\DISPLAY1", 2880, 1620, 1.5), 1,
            Rect::new(0.0, 0.0, 1920.0, 1080.0), &Rect::new(100.0, 50.0, 640.0, 360.0))
    }

    #[test]
    fn the_last_area_is_captured_in_the_screen_pixels() {
        let current = [identity(r"\\.\DISPLAY1", 2880, 1620, 1.5)];
        assert_eq!(plan(Some(&saved()), Some(&current)), Plan::Capture((150, 75, 960, 540)));
        // 100% 的螢幕：點就是像素。
        let plain = LastArea::new(&identity(r"\\.\DISPLAY1", 1920, 1080, 1.0), 1,
            Rect::new(0.0, 0.0, 1920.0, 1080.0), &Rect::new(0.0, 0.0, 1920.0, 1080.0));
        assert_eq!(plan(Some(&plain), Some(&[identity(r"\\.\DISPLAY1", 1920, 1080, 1.0)])),
            Plan::Capture((0, 0, 1920, 1080)), "the whole screen still fits");
    }

    #[test]
    fn with_nothing_saved_the_selection_screen_opens_and_says_so() {
        let current = [identity(r"\\.\DISPLAY1", 2880, 1620, 1.5)];
        assert_eq!(plan(None, Some(&current)), Plan::Choose(NOTHING_SAVED));
    }

    #[test]
    fn a_changed_resolution_scale_or_layout_falls_back_to_choosing_again() {
        let saved = saved();
        for current in [
            vec![identity(r"\\.\DISPLAY1", 1920, 1080, 1.0)],
            vec![identity(r"\\.\DISPLAY1", 2880, 1620, 1.25)],
            vec![identity(r"\\.\DISPLAY2", 2880, 1620, 1.5)],
            vec![DisplayIdentity { physical_x: 1920, ..identity(r"\\.\DISPLAY1", 2880, 1620, 1.5) }],
            // 兩個一模一樣的螢幕認不出是哪一個。
            vec![identity(r"\\.\DISPLAY1", 2880, 1620, 1.5), identity(r"\\.\DISPLAY1", 2880, 1620, 1.5)],
            vec![],
        ] {
            assert_eq!(plan(Some(&saved), Some(&current)), Plan::Choose(LAYOUT_CHANGED), "{current:?}");
        }
        assert_eq!(plan(Some(&saved), None), Plan::Choose(LAYOUT_CHANGED), "displays could not be read");
    }

    #[test]
    fn an_area_outside_the_screen_or_too_small_is_never_captured() {
        let outside = LastArea { x: 1800.0, ..saved() };
        assert_eq!(pixel_area(&outside), None);
        let tiny = LastArea { width: 0.5, ..saved() };
        assert_eq!(pixel_area(&tiny), None);
        let broken = LastArea { y: f64::NAN, ..saved() };
        assert_eq!(pixel_area(&broken), None);
        // 小數誤差不超過螢幕邊：貼齊右下角的範圍照樣截得到。
        let edge = LastArea { x: 1280.0, y: 720.0, width: 640.2, height: 360.2, ..saved() };
        assert_eq!(pixel_area(&edge), Some((1920, 1080, 960, 540)));
    }

    #[test]
    fn a_saved_file_reads_back_and_a_broken_one_counts_as_nothing_saved() {
        let data = serde_json::to_vec(&saved()).unwrap();
        assert_eq!(parse(Some(&data)), Some(saved()));
        assert_eq!(parse(Some(b"{")), None);
        assert_eq!(parse(None), None);
    }
}
