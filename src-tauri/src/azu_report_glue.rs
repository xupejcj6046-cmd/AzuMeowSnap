//! AzuMeowSnap: error reports (series rule 5, shared crate `azu-report`).
//!
//! Error code table (first version, see the series spec):
//! - `E0000` panic or an error without its own code
//! - `E1000` an error shown to the user in a banner (`state::emit_error`);
//!   the call site tells them apart
//! - `E1005` an uncaught error in the web interface
//!
//! Only fixed fields ever leave the computer (see azu-report's schema). Error
//! messages stay in the local log.

use azu_report::{Mode, Reporter};
use serde::Serialize;
use std::sync::atomic::{AtomicU32, Ordering};

pub const APP: &str = "AzuMeowSnap";
pub const DISPLAY_NAME: &str = "阿梓喵截";
pub const ISSUE_REPO: &str = "xupejcj6046-cmd/AzuMeowSnap";

pub const CODE_BANNER: &str = "E1000";
pub const CODE_FRONTEND: &str = "E1005";
/// Frontend errors recorded per run, at most (the rest only go to the log).
const FRONTEND_MAX: u32 = 3;
/// Frontend errors written to the log per run, at most: a page that keeps
/// throwing must not grow the log without end (each entry is up to ~5 KB).
const FRONTEND_LOG_MAX: u32 = 50;

static FRONTEND_COUNT: AtomicU32 = AtomicU32::new(0);

/// Called at the start of `setup`, i.e. after the single-instance check: a
/// second launch that hands over to the running copy and exits is not an
/// abnormal exit.
pub fn init() -> &'static Reporter {
    let mut cfg = azu_report::Config::new(
        APP,
        DISPLAY_NAME,
        &crate::azu_update_check::current_version(),
        ISSUE_REPO,
    );
    #[cfg(windows)]
    {
        cfg.log_dir = crate::diagnostics::windows_log_dir();
    }
    let rep = azu_report::init(cfg);
    rep.startup_check();
    rep
}

pub fn finish() {
    if let Some(rep) = azu_report::global() {
        rep.finish();
    }
}

/// Records an error banner at the caller's location (local file only).
pub fn record_banner(location: &std::panic::Location<'_>) {
    if let Some(rep) = azu_report::global() {
        rep.error_at(
            CODE_BANNER,
            &format!("{}:{}:{}", location.file(), location.line(), location.column()),
        );
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AzuReportDto {
    /// "ask" | "auto" | "never"
    pub mode: String,
    pub privacy: String,
}

fn mode_name(m: Mode) -> &'static str {
    match m {
        Mode::Ask => "ask",
        Mode::Auto => "auto",
        Mode::Never => "never",
    }
}

fn parse_mode(s: &str) -> Option<Mode> {
    match s {
        "ask" => Some(Mode::Ask),
        "auto" => Some(Mode::Auto),
        "never" => Some(Mode::Never),
        _ => None,
    }
}

fn reporter() -> Result<&'static Reporter, String> {
    azu_report::global().ok_or_else(|| "錯誤回報還沒啟動".to_string())
}

fn status(rep: &Reporter) -> AzuReportDto {
    AzuReportDto { mode: mode_name(rep.mode()).into(), privacy: azu_report::PRIVACY.into() }
}

#[tauri::command]
pub fn azu_report_status() -> Result<AzuReportDto, String> {
    Ok(status(reporter()?))
}

#[tauri::command]
pub fn azu_report_set_mode(mode: String) -> Result<AzuReportDto, String> {
    let rep = reporter()?;
    let m = parse_mode(&mode).ok_or_else(|| "不認得的選項".to_string())?;
    rep.set_mode(m).map_err(|e| format!("存不了設定：{e}"))?;
    Ok(status(rep))
}

#[tauri::command]
pub fn azu_report_open_logs() -> Result<(), String> {
    if reporter()?.open_log_folder() {
        Ok(())
    } else {
        Err("打不開紀錄資料夾".into())
    }
}

#[tauri::command]
pub fn azu_report_open_issue() -> Result<(), String> {
    if reporter()?.open_issue() {
        Ok(())
    } else {
        Err("打不開回報問題頁".into())
    }
}

/// An uncaught error from the web interface. The text goes to the local log
/// only; the report (if any) carries code E1005 and no location.
#[tauri::command]
pub fn azu_report_frontend_error(message: String, stack: String) {
    let cut = |s: &str, n: usize| s.chars().take(n).collect::<String>();
    let seen = FRONTEND_COUNT.fetch_add(1, Ordering::Relaxed);
    match frontend_log(seen) {
        FrontendLog::Full => log::error!("[frontend] {}\n{}", cut(&message, 1000), cut(&stack, 4000)),
        FrontendLog::LastNote => log::error!("[frontend] {FRONTEND_LOG_MAX} errors this run; further ones are not logged"),
        FrontendLog::Skip => {}
    }
    if seen < FRONTEND_MAX {
        if let Some(rep) = azu_report::global() {
            rep.error_at(CODE_FRONTEND, "");
        }
    }
}

#[derive(Debug, PartialEq)]
enum FrontendLog {
    Full,
    LastNote,
    Skip,
}

/// What to log for the frontend error numbered `seen` (from 0) in this run.
fn frontend_log(seen: u32) -> FrontendLog {
    match seen {
        n if n < FRONTEND_LOG_MAX => FrontendLog::Full,
        n if n == FRONTEND_LOG_MAX => FrontendLog::LastNote,
        _ => FrontendLog::Skip,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frontend_errors_stop_filling_the_log_after_a_limit() {
        assert_eq!(frontend_log(0), FrontendLog::Full);
        assert_eq!(frontend_log(FRONTEND_LOG_MAX - 1), FrontendLog::Full);
        assert_eq!(frontend_log(FRONTEND_LOG_MAX), FrontendLog::LastNote, "says once that the rest are left out");
        assert_eq!(frontend_log(FRONTEND_LOG_MAX + 1), FrontendLog::Skip);
        assert_eq!(frontend_log(u32::MAX), FrontendLog::Skip);
        assert!(FRONTEND_MAX <= FRONTEND_LOG_MAX, "every reported error is also in the log");
    }

    #[test]
    fn modes_roundtrip() {
        for m in ["ask", "auto", "never"] {
            assert_eq!(mode_name(parse_mode(m).unwrap()), m);
        }
        assert!(parse_mode("always").is_none());
    }

    #[test]
    fn version_and_app_pass_the_shared_schema() {
        let s = azu_report::schema::schema();
        assert!(s.valid_app(APP));
        assert!(s.valid_version(&crate::azu_update_check::current_version()));
        assert!(s.valid_code(CODE_BANNER) && s.valid_code(CODE_FRONTEND));
    }

    #[test]
    fn update_install_removes_the_marker_before_the_process_exits() {
        // The update ends the process right after the helper starts.
        let updates = include_str!("azu_update_check.rs");
        let install = updates.find("ready.install_and_restart()").expect("install call");
        let finish = updates.find("crate::azu_report_glue::finish();").expect("finish before exit");
        let exit = updates.find("app.exit(0);").expect("exit after install");
        assert!(install < finish && finish < exit);
    }

    #[test]
    fn banner_location_maps_to_our_module() {
        let loc = azu_report::sanitize::location(APP, r"src\state.rs:1082:5");
        assert_eq!(loc, "kiri/src/state.rs:1082");
    }
}
