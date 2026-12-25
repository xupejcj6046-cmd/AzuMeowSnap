//! 接手 ShareX（Alt+Print Screen）：capture the window in front without the
//! selection screen. The picture is saved to the library and copied, and the
//! usual saved card appears, like a screenshot confirmed with Enter.
//!
//! Nothing happens while another capture, a scrolling capture or a recording
//! start is open. With no window in front (or a minimized one) the normal
//! selection screen opens instead, so the key never does nothing.

use crate::state::AppState;
use tauri::{AppHandle, Manager};

/// Whether a window capture may start now. Pure, for the tests.
pub(crate) fn may_start(capture_open: bool, scroll_active: bool) -> bool {
    !capture_open && !scroll_active
}

pub(crate) fn schedule(app: &AppHandle, source: &'static str) {
    let Some(state) = app.try_state::<AppState>() else {
        log::warn!("[{source}] window capture ignored before app state was ready");
        return;
    };
    let capture_open = state.capture.lock().unwrap().session.is_some();
    let scroll_active = crate::scroll_capture::ensure_idle(app).is_err();
    if !may_start(capture_open, scroll_active) {
        log::info!("[{source}] window capture ignored while another capture is open");
        return;
    }
    // Same gate as the selection screen: a second press while this one is
    // still capturing is folded into it.
    let Some(permit) = state.capture_schedule.try_begin() else {
        log::debug!("[{source}] window capture coalesced with pending request");
        return;
    };
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("azu-window-capture".into())
        .spawn(move || {
            let outcome = {
                let _permit = permit;
                capture_and_save(&app)
            };
            match outcome {
                Ok(true) => log::info!("[{source}] window capture saved"),
                Ok(false) => {
                    log::info!("[{source}] no window in front: opening the selection screen");
                    crate::schedule_capture_start(&app, source);
                }
                Err(error) => {
                    log::warn!("[{source}] window capture failed: {error}");
                    crate::state::emit_notice(&app, "Could not capture the window".into(), "exclamationmark.triangle".into());
                }
            }
        });
    if let Err(error) = spawned {
        log::warn!("[{source}] could not start the window capture: {error}");
    }
}

/// `Ok(false)`: there was no window to capture.
#[cfg(windows)]
fn capture_and_save(app: &AppHandle) -> Result<bool, String> {
    let Some(shot) = crate::capture::current::capture_foreground_window()
        .map_err(|error| format!("Could not capture the window: {error}"))?
    else {
        return Ok(false);
    };
    let monitor = app
        .monitor_from_point(f64::from(shot.center.0), f64::from(shot.center.1))
        .ok()
        .flatten();
    crate::commands::save_window_capture(app, &shot.png, (shot.width, shot.height), shot.title, monitor)?;
    Ok(true)
}

/// Other systems have no direct window capture yet: use the selection screen.
#[cfg(not(windows))]
fn capture_and_save(_app: &AppHandle) -> Result<bool, String> {
    Ok(false)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_window_capture_waits_for_any_open_capture() {
        assert!(super::may_start(false, false));
        assert!(!super::may_start(true, false), "the selection screen is open");
        assert!(!super::may_start(false, true), "a scrolling capture is open");
        assert!(!super::may_start(true, true));
    }

    #[cfg(windows)]
    #[test]
    fn the_window_is_cut_to_the_screen_it_is_on() {
        use crate::capture::current::window_crop_on_monitor as crop;
        let screen = (0, 0, 1920, 1080);
        assert_eq!(crop((100, 50, 900, 650), screen), Some((100, 50, 800, 600)));
        // A maximized window sticks out a few pixels past the edges.
        assert_eq!(crop((-8, -8, 1928, 1088), screen), Some((0, 0, 1920, 1080)));
        // Half on the second screen, to the right: only the part on this one.
        assert_eq!(crop((1500, 100, 2500, 700), screen), Some((1500, 100, 420, 600)));
        // A second screen left of the main one has negative coordinates.
        assert_eq!(crop((-1800, 100, -1000, 500), (-1920, 0, 1920, 1080)), Some((120, 100, 800, 400)));
        // Entirely on another screen, or too thin to be a picture.
        assert_eq!(crop((2000, 0, 2600, 400), screen), None);
        assert_eq!(crop((10, 10, 11, 400), screen), None);
    }
}
