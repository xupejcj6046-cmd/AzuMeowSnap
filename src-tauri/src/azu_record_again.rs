//! 錄 GIF 與短影片：照上次的範圍錄（規格 12/25 第 3 節）。
//! Remembers the last recording's display and area, and starts a recording
//! there again without the area picker. Kept out of the upstream recording code.

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::capture::DisplayIdentity;
use crate::commands::RectDto;
use crate::core::geometry::Rect;
use crate::state::AppState;

/// What is saved after a recording starts. Not part of the settings export:
/// another computer has other displays.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LastRecordingArea {
    pub device_name: String,
    pub physical_x: i32,
    pub physical_y: i32,
    pub physical_width: u32,
    pub physical_height: u32,
    pub scale_factor: f64,
    pub display_id: u32,
    /// Global display frame in points.
    pub screen_x: f64,
    pub screen_y: f64,
    pub screen_width: f64,
    pub screen_height: f64,
    /// Display-local recording area in points.
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Smallest area the picker allows to record, in points.
const MIN_SIDE: f64 = 2.0;
/// Largest display side accepted from the file, in points or pixels.
const MAX_SIDE: f64 = 100_000.0;

impl LastRecordingArea {
    pub fn new(identity: &DisplayIdentity, display_id: u32, screen_frame: Rect, region: &Rect) -> Self {
        Self {
            device_name: identity.device_name.clone(),
            physical_x: identity.physical_x,
            physical_y: identity.physical_y,
            physical_width: identity.physical_width,
            physical_height: identity.physical_height,
            scale_factor: identity.scale_factor,
            display_id,
            screen_x: screen_frame.x,
            screen_y: screen_frame.y,
            screen_width: screen_frame.width,
            screen_height: screen_frame.height,
            x: region.x,
            y: region.y,
            width: region.width,
            height: region.height,
        }
    }

    pub fn identity(&self) -> DisplayIdentity {
        DisplayIdentity {
            device_name: self.device_name.clone(),
            physical_x: self.physical_x,
            physical_y: self.physical_y,
            physical_width: self.physical_width,
            physical_height: self.physical_height,
            scale_factor: self.scale_factor,
        }
    }

    pub fn screen_frame(&self) -> Rect {
        Rect::new(self.screen_x, self.screen_y, self.screen_width, self.screen_height)
    }

    pub fn region(&self) -> RectDto {
        RectDto { x: self.x, y: self.y, width: self.width, height: self.height }
    }

    /// Bad numbers (negative, huge, not numbers, outside the display) mean
    /// "nothing saved", never a recording somewhere unexpected.
    pub fn is_sane(&self) -> bool {
        let finite = [self.scale_factor, self.screen_x, self.screen_y, self.screen_width, self.screen_height,
            self.x, self.y, self.width, self.height].iter().all(|value| value.is_finite());
        finite
            && !self.device_name.is_empty()
            && (1.0..=8.0).contains(&self.scale_factor)
            && self.physical_width > 0 && self.physical_height > 0
            && f64::from(self.physical_width) <= MAX_SIDE && f64::from(self.physical_height) <= MAX_SIDE
            && self.screen_width > 0.0 && self.screen_height > 0.0
            && self.screen_width <= MAX_SIDE && self.screen_height <= MAX_SIDE
            && self.width >= MIN_SIDE && self.height >= MIN_SIDE
            && self.x >= 0.0 && self.y >= 0.0
            && self.x + self.width <= self.screen_width + 0.5
            && self.y + self.height <= self.screen_height + 0.5
            // The display frame in points must still match its pixels and scale.
            && (self.screen_width * self.scale_factor - f64::from(self.physical_width)).abs() <= 2.0
            && (self.screen_height * self.scale_factor - f64::from(self.physical_height)).abs() <= 2.0
    }
}

pub fn parse(data: Option<&[u8]>) -> Option<LastRecordingArea> {
    data.and_then(|data| serde_json::from_slice::<LastRecordingArea>(data).ok())
        .filter(LastRecordingArea::is_sane)
}

/// Whether the saved display is still there, unchanged and the only match.
pub fn still_matches(saved: &LastRecordingArea, current: &[DisplayIdentity]) -> bool {
    let expected = saved.identity();
    current.iter().filter(|candidate| **candidate == expected).count() == 1
}

fn path(app: &AppHandle) -> std::path::PathBuf {
    app.path()
        .app_config_dir()
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("azu-last-recording-area.json")
}

pub fn load(app: &AppHandle) -> Option<LastRecordingArea> {
    parse(std::fs::read(path(app)).ok().as_deref())
}

pub fn save(app: &AppHandle, area: &LastRecordingArea) {
    if !area.is_sane() { return; }
    if let Err(error) = crate::state::save_preference_at(&path(app), area) {
        log::warn!("record again: could not remember the recording area: {error}");
    }
}

/// Starts a recording in the last area, or the usual picker with a reason
/// when that area can't be used any more.
pub fn record_same_area_again(app: &AppHandle, source: &'static str) {
    let Some(saved) = load(app) else {
        log::info!("[{source}] record again: nothing saved yet, choosing an area");
        crate::toggle_recording(app, source);
        return;
    };
    let current = current_identities();
    if !current.as_deref().is_some_and(|current| still_matches(&saved, current)) {
        log::info!("[{source}] record again: the display layout changed");
        crate::state::emit_notice_local(app, "The screen layout changed. Please choose the area again.".into(),
            "exclamationmark.triangle".into());
        crate::toggle_recording(app, source);
        return;
    }
    let app = app.clone();
    std::mem::drop(tauri::async_runtime::spawn(async move {
        if let Err(error) = start_in(&app, &saved).await {
            log::warn!("[{source}] record again could not start: {error}");
        }
    }));
}

#[cfg(windows)]
fn current_identities() -> Option<Vec<DisplayIdentity>> {
    crate::capture::windows::current_display_identities().ok()
}

#[cfg(not(windows))]
fn current_identities() -> Option<Vec<DisplayIdentity>> {
    // Other platforms do not identify displays this way; always pick again.
    None
}

async fn start_in(app: &AppHandle, saved: &LastRecordingArea) -> Result<(), String> {
    crate::scroll_capture::ensure_idle(app)?;
    {
        let state = app.state::<AppState>();
        let mut capture = state.capture.lock().unwrap();
        if capture.session.is_some() {
            return Err("A capture is already open.".into());
        }
        let recording = state.recording.lock().unwrap();
        if recording.is_starting || recording.is_recording || recording.is_paused
            || recording.is_transitioning || recording.is_finalizing {
            return Err("A recording session is active.".into());
        }
        drop(recording);
        let (pid, name) = crate::platform::frontmost_application()
            .map(|(pid, name)| (Some(pid), name))
            .unwrap_or((None, None));
        // No overlay and no frozen image: the recorder only needs where to record.
        capture.session = Some(crate::state::CaptureSession {
            capture_id: uuid::Uuid::new_v4(),
            initial_mode: crate::state::CaptureMode::Record,
            launch: Default::default(),
            display: crate::capture::CapturedDisplay {
                png_data: std::sync::Arc::from(Vec::<u8>::new()),
                cursor_png_data: None,
                pixel_width: i64::from(saved.physical_width),
                pixel_height: i64::from(saved.physical_height),
                screen_frame: saved.screen_frame(),
                window_rects: Vec::new(),
                display_id: saved.display_id,
                display_identity: Some(saved.identity()),
                backing_scale: saved.scale_factor,
            },
            source_application: name,
            return_pid: pid,
            was_kiri_frontmost: pid == Some(std::process::id()),
            hidden_windows: Vec::new(),
            overlay_labels: Vec::new(),
            annotation: None,
        });
    }
    let options = app.state::<AppState>().saved_recording_options.lock().unwrap().clone();
    let result = crate::commands::start_recording_flow(app.clone(), crate::commands::StartRecordingRequest {
        region: saved.region(),
        options,
    }).await;
    if result.is_err() {
        // Never leave the invisible session behind to block the next capture.
        let state = app.state::<AppState>();
        let mut capture = state.capture.lock().unwrap();
        if capture.session.as_ref().is_some_and(|session| session.overlay_labels.is_empty()) {
            capture.session = None;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(name: &str, scale: f64) -> DisplayIdentity {
        DisplayIdentity { device_name: name.into(), physical_x: 0, physical_y: 0,
            physical_width: 2880, physical_height: 1620, scale_factor: scale }
    }

    fn area() -> LastRecordingArea {
        LastRecordingArea::new(&identity(r"\\.\DISPLAY1", 1.5), 1,
            Rect::new(0.0, 0.0, 1920.0, 1080.0), &Rect::new(100.0, 50.0, 640.0, 360.0))
    }

    #[test]
    fn a_saved_area_reads_back_and_bad_values_count_as_nothing_saved() {
        let saved = area();
        let data = serde_json::to_vec(&saved).unwrap();
        assert_eq!(parse(Some(&data)), Some(saved.clone()));
        assert_eq!(parse(None), None);
        assert_eq!(parse(Some(b"not json")), None);
        for broken in [
            LastRecordingArea { width: -5.0, ..saved.clone() },
            LastRecordingArea { x: f64::NAN, ..saved.clone() },
            LastRecordingArea { width: 1e12, ..saved.clone() },
            LastRecordingArea { x: 1800.0, ..saved.clone() },
            LastRecordingArea { scale_factor: 0.0, ..saved.clone() },
            LastRecordingArea { screen_width: 1000.0, ..saved.clone() },
            LastRecordingArea { device_name: String::new(), ..saved.clone() },
        ] {
            assert!(!broken.is_sane(), "{broken:?}");
            assert_eq!(parse(Some(&serde_json::to_vec(&broken).unwrap())), None);
        }
        let json = String::from_utf8(serde_json::to_vec(&saved).unwrap()).unwrap();
        assert_eq!(parse(Some(json.replace("640.0", "\"big\"").as_bytes())), None);
    }

    #[test]
    fn the_same_display_must_still_be_there_unchanged_and_only_once() {
        let saved = area();
        assert!(still_matches(&saved, &[identity(r"\\.\DISPLAY1", 1.5)]));
        assert!(still_matches(&saved, &[identity(r"\\.\DISPLAY2", 1.0), identity(r"\\.\DISPLAY1", 1.5)]),
            "a reordered layout still finds it");
        assert!(!still_matches(&saved, &[identity(r"\\.\DISPLAY1", 1.25)]), "the scale changed");
        assert!(!still_matches(&saved, &[DisplayIdentity { physical_width: 1920, ..identity(r"\\.\DISPLAY1", 1.5) }]),
            "the resolution changed");
        assert!(!still_matches(&saved, &[identity(r"\\.\DISPLAY2", 1.5)]), "the display is gone");
        assert!(!still_matches(&saved, &[]));
    }
}
