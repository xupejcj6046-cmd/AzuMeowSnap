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
/// 截到了，但複製和存檔都失敗（只複製成功時，存檔那邊已經說「已複製，但無法儲存」）。
pub const SAVE_FAILED: &str = "Couldn't copy or save the screenshot";

fn path(app: &AppHandle) -> std::path::PathBuf {
    app.path()
        .app_config_dir()
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("azu-last-capture-area.json")
}

/// 這次開著的期間，最後一次框選記下了什麼（審查 B1）。檔案寫不進去、或範圍
/// 不合理時，也不會回頭去用檔案裡更早的範圍。`None`：這次還沒框過，讀檔。
static LATEST: std::sync::Mutex<Option<Remembered>> = std::sync::Mutex::new(None);

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Remembered {
    Area(LastArea),
    /// 最後一次框的範圍不合理，記不了：請使用者重新框。
    Unusable,
}

fn load(app: &AppHandle) -> Option<Remembered> {
    let latest = LATEST.lock().unwrap().clone();
    latest_or_file(latest, || parse(std::fs::read(path(app)).ok().as_deref()))
}

/// 這次框過就用這次的；還沒框過才讀檔（上次開喵截時記的）。
pub(crate) fn latest_or_file(
    latest: Option<Remembered>,
    file: impl FnOnce() -> Option<LastArea>,
) -> Option<Remembered> {
    latest.or_else(|| file().map(Remembered::Area))
}

/// 截圖在選範圍畫面完成時記下那一塊。寫檔失敗只影響下次開喵截，這次照樣記得。
pub fn save(app: &AppHandle, area: &LastArea) {
    let remembered = remember(area, |area| crate::state::save_preference_at(&path(app), area).map_err(|error| error.to_string()));
    *LATEST.lock().unwrap() = Some(remembered);
}

pub(crate) fn remember(area: &LastArea, write: impl FnOnce(&LastArea) -> Result<(), String>) -> Remembered {
    if !area.is_sane() {
        return Remembered::Unusable;
    }
    if let Err(error) = write(area) {
        log::warn!("capture again: could not write the area to disk (kept for this session): {error}");
    }
    Remembered::Area(area.clone())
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
/// 算法跟按 Enter 截圖一樣（`commands.rs` 的 `crop_annotation_source`）：寬高各自
/// 四捨五入，左上角四捨五入後收在螢幕裡，同一塊兩種截法一樣大（審查 B2）。
pub(crate) fn pixel_area(saved: &LastArea) -> Option<(u32, u32, u32, u32)> {
    if !saved.is_sane() {
        return None;
    }
    let screen_width = f64::from(saved.physical_width);
    let screen_height = f64::from(saved.physical_height);
    let scale_x = screen_width / saved.screen_width;
    let scale_y = screen_height / saved.screen_height;
    let width = (saved.width * scale_x).round();
    let height = (saved.height * scale_y).round();
    if width < 2.0 || height < 2.0 || width > screen_width || height > screen_height {
        return None;
    }
    let left = (saved.x * scale_x).round().clamp(0.0, screen_width - width);
    let top = (saved.y * scale_y).round().clamp(0.0, screen_height - height);
    Some((left as u32, top as u32, width as u32, height as u32))
}

pub(crate) fn schedule(app: &AppHandle, source: &'static str) {
    let Some(state) = app.try_state::<AppState>() else {
        log::warn!("[{source}] capture again ignored before app state was ready");
        return;
    };
    // 按完 Enter、框選畫面還在關的時候也不截，免得截到它（審查 B9）。
    let capture_open = state.capture.lock().unwrap().session.is_some()
        || state.pending_capture_completion.lock().unwrap().is_some();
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

/// 截圖這一步失敗，還是截到了、只是存檔（或複製）失敗。
#[derive(Debug)]
pub(crate) enum Failure {
    Capture(String),
    Save { message: String, copied: bool },
}

/// 截不到才重開框選；截到了但存不了，已經有「已複製，但無法儲存」之類的提示，
/// 重開框選說「截不到」反而不對（審查 B3）。
pub(crate) fn reopen_reason(failure: &Failure) -> Option<&'static str> {
    match failure {
        Failure::Capture(_) => Some(CAPTURE_FAILED),
        Failure::Save { .. } => None,
    }
}

/// `None`：已經截好（或已經提示存檔失敗）。`Some(原因)`：要改開一般框選。
fn capture_or_reason(app: &AppHandle, source: &'static str) -> Option<&'static str> {
    let saved = match load(app) {
        Some(Remembered::Unusable) => {
            log::info!("[{source}] capture again: the last selection could not be remembered");
            return Some(CAPTURE_FAILED);
        }
        Some(Remembered::Area(area)) => Some(area),
        None => None,
    };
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
        Err(failure) => {
            match &failure {
                Failure::Capture(message) => log::warn!("[{source}] capture again could not capture: {message}"),
                Failure::Save { message, copied } => {
                    log::warn!("[{source}] capture again could not save (copied={copied}): {message}")
                }
            }
            if let Failure::Save { copied: false, .. } = failure {
                crate::state::emit_notice(app, SAVE_FAILED.into(), "exclamationmark.triangle.fill".into());
            }
            reopen_reason(&failure)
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
fn capture_and_save(app: &AppHandle, saved: &LastArea, area: (u32, u32, u32, u32)) -> Result<(), Failure> {
    let png = crate::capture::current::capture_display_area(&saved.identity(), area)
        .map_err(|error| Failure::Capture(format!("Could not capture the area: {error}")))?;
    let title = crate::platform::frontmost_application().and_then(|(_, name)| name);
    let center_x = f64::from(saved.physical_x) + f64::from(area.0) + f64::from(area.2) / 2.0;
    let center_y = f64::from(saved.physical_y) + f64::from(area.1) + f64::from(area.3) / 2.0;
    let monitor = app.monitor_from_point(center_x, center_y).ok().flatten();
    crate::commands::save_window_capture(app, &png, (area.2, area.3), title, monitor)
        .map_err(|failure| Failure::Save { message: failure.message, copied: failure.copied })
}

#[cfg(not(windows))]
fn capture_and_save(_app: &AppHandle, _saved: &LastArea, _area: (u32, u32, u32, u32)) -> Result<(), Failure> {
    Err(Failure::Capture("Capturing the same area again is only available on Windows.".into()))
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

    /// 審查 B2：150% 縮放、x=101、寬 101 點，按 Enter 截出來寬 152 像素，重截也要 152。
    #[test]
    fn the_same_area_is_as_big_as_the_enter_capture() {
        let odd = LastArea::new(&identity(r"\\.\DISPLAY1", 2880, 1620, 1.5), 1,
            Rect::new(0.0, 0.0, 1920.0, 1080.0), &Rect::new(101.0, 33.0, 101.0, 67.0));
        // 按 Enter：寬 = round(101 × 1.5) = 152，高 = round(67 × 1.5) = 101，
        // 左 = round(101 × 1.5) = 152，上 = round(33 × 1.5) = 50。
        assert_eq!(pixel_area(&odd), Some((152, 50, 152, 101)));
        let current = [identity(r"\\.\DISPLAY1", 2880, 1620, 1.5)];
        assert_eq!(plan(Some(&odd), Some(&current)), Plan::Capture((152, 50, 152, 101)));
        // 125%：寬 = round(101 × 1.25) = 126。
        let quarter = LastArea::new(&identity(r"\\.\DISPLAY1", 2400, 1350, 1.25), 1,
            Rect::new(0.0, 0.0, 1920.0, 1080.0), &Rect::new(101.0, 101.0, 101.0, 101.0));
        assert_eq!(pixel_area(&quarter), Some((126, 126, 126, 126)));
    }

    /// 審查 B1：這次框的範圍寫不進檔案，重截也要截這次的，不能截檔案裡更早的。
    #[test]
    fn the_latest_selection_wins_even_when_it_could_not_be_written() {
        let older = saved();
        let newer = LastArea { x: 300.0, ..saved() };
        let remembered = remember(&newer, |_| Err("disk full".into()));
        assert_eq!(remembered, Remembered::Area(newer.clone()));
        assert_eq!(latest_or_file(Some(remembered), || Some(older.clone())), Some(Remembered::Area(newer)));
        // 範圍不合理記不了：也不回頭用更早的，改請使用者重新框。
        let mut written = false;
        let broken = remember(&LastArea { width: f64::NAN, ..saved() }, |_| { written = true; Ok(()) });
        assert!(!written);
        assert_eq!(latest_or_file(Some(broken), || Some(older.clone())), Some(Remembered::Unusable));
        // 這次還沒框過：讀檔。
        assert_eq!(latest_or_file(None, || Some(older.clone())), Some(Remembered::Area(older)));
        assert_eq!(latest_or_file(None, || None), None);
    }

    /// 審查 B3：截到了只是存不了，不重開框選、不說「截不到」。
    #[test]
    fn a_save_failure_does_not_reopen_the_selection_screen() {
        assert_eq!(reopen_reason(&Failure::Capture("gone".into())), Some(CAPTURE_FAILED));
        assert_eq!(reopen_reason(&Failure::Save { message: "disk full".into(), copied: true }), None);
        assert_eq!(reopen_reason(&Failure::Save { message: "disk full".into(), copied: false }), None);
    }

    #[test]
    fn a_saved_file_reads_back_and_a_broken_one_counts_as_nothing_saved() {
        let data = serde_json::to_vec(&saved()).unwrap();
        assert_eq!(parse(Some(&data)), Some(saved()));
        assert_eq!(parse(Some(b"{")), None);
        assert_eq!(parse(None), None);
    }
}
