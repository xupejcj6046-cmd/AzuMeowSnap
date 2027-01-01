//! 捲動截圖的診斷紀錄。**預設關閉，關著的時候一張畫面都不留。**
//!
//! 捲動截圖接不上、又沒辦法在別台電腦重現時用：開喵截之前先設環境變數
//! `AZUMEOWSNAP_SCROLL_DIAG=1`，之後捲動截圖每次有畫面接不上，就把最近的原始畫面
//! （接不上的那一張、它前面最多 30 張、後面 5 張）存成 PNG，放在
//! `%TEMP%\AzuMeowSnap-scroll-diag\<開始時間>\`，只存在這台電腦，不會上傳。
//! 一次捲動截圖最多存 90 張；`unmatched.txt` 記哪幾張接不上。
//! 沒設這個環境變數（或設成 0、空的）就完全不記錄、不存檔。

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::io::Write;
use std::path::{Path, PathBuf};

use image::RgbaImage;

pub const ENV: &str = "AZUMEOWSNAP_SCROLL_DIAG";
/// 接不上之前最多留幾張。
const MAX_RECENT: usize = 30;
/// 留著的畫面最多占多少記憶體（全螢幕一張約 8 MB）。
const MAX_RECENT_BYTES: usize = 256 * 1024 * 1024;
/// 接不上之後再多存幾張。
const AFTER: u32 = 5;
/// 一次捲動截圖最多存幾張。
const MAX_FILES: usize = 90;

/// 環境變數的值算不算「開」：只有 1、true、on、yes（不分大小寫）。
pub fn enabled(value: Option<&OsStr>) -> bool {
    value
        .and_then(OsStr::to_str)
        .map(|value| value.trim().to_ascii_lowercase())
        .is_some_and(|value| matches!(value.as_str(), "1" | "true" | "on" | "yes"))
}

pub struct FrameLog {
    dir: PathBuf,
    keep: usize,
    recent: VecDeque<(u64, RgbaImage)>,
    written: usize,
    /// 接不上之後還要直接存幾張。
    after: u32,
    failed: bool,
}

impl FrameLog {
    /// 環境變數開著才有；沒開回傳 `None`，呼叫的人就什麼都不做。
    pub fn from_env(width: u32, height: u32) -> Option<Self> {
        if !enabled(std::env::var_os(ENV).as_deref()) {
            return None;
        }
        let started = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_millis());
        let dir = std::env::temp_dir().join("AzuMeowSnap-scroll-diag").join(started.to_string());
        log::warn!("[scroll] diagnostic frame log is ON ({ENV}): frames that fail to connect are saved under {}", dir.display());
        Some(Self::new(dir, width, height))
    }

    pub fn new(dir: PathBuf, width: u32, height: u32) -> Self {
        let frame_bytes = (width as usize * height as usize * 4).max(1);
        Self {
            dir,
            keep: (MAX_RECENT_BYTES / frame_bytes).clamp(2, MAX_RECENT),
            recent: VecDeque::new(),
            written: 0,
            after: 0,
            failed: false,
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// 記一張畫面。`unmatched`：這一張接不上。回傳這次存了幾張。
    pub fn record(&mut self, index: u64, frame: &RgbaImage, unmatched: bool) -> usize {
        if self.failed || self.written >= MAX_FILES {
            return 0;
        }
        self.recent.push_back((index, frame.clone()));
        while self.recent.len() > self.keep {
            self.recent.pop_front();
        }
        if unmatched {
            self.after = AFTER;
        } else if self.after == 0 {
            return 0;
        } else {
            self.after -= 1;
        }
        let before = self.written;
        if let Err(error) = self.flush(unmatched.then_some(index)) {
            log::warn!("[scroll] diagnostic frame log stopped: {error}");
            self.failed = true;
            self.recent.clear();
        }
        self.written - before
    }

    fn flush(&mut self, unmatched: Option<u64>) -> Result<(), String> {
        // 存的是螢幕畫面：共用暫存資料夾的系統上只給自己讀。
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&self.dir).map_err(|error| error.to_string())?;
        // 快到張數上限時留最新的：接不上的那一張一定要存到。
        let room = MAX_FILES - self.written;
        while self.recent.len() > room {
            self.recent.pop_front();
        }
        while self.written < MAX_FILES {
            let Some((index, frame)) = self.recent.pop_front() else { break };
            frame.save(self.dir.join(format!("{index:06}.png"))).map_err(|error| error.to_string())?;
            self.written += 1;
        }
        self.recent.clear();
        if let Some(index) = unmatched {
            let mut list = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.dir.join("unmatched.txt"))
                .map_err(|error| error.to_string())?;
            writeln!(list, "{index:06}").map_err(|error| error.to_string())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(seed: u8) -> RgbaImage {
        RgbaImage::from_fn(8, 6, |x, y| image::Rgba([seed, x as u8, y as u8, 255]))
    }

    fn files(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .map(|entries| entries.filter_map(|entry| entry.ok()?.file_name().into_string().ok()).collect())
            .unwrap_or_default();
        names.sort();
        names
    }

    #[test]
    fn the_log_is_off_unless_the_switch_is_clearly_on() {
        for value in [None, Some(""), Some("0"), Some("false"), Some("off"), Some("no"), Some("2"), Some("anything")] {
            assert!(!enabled(value.map(OsStr::new)), "{value:?}");
        }
        for value in ["1", "true", "TRUE", "on", "Yes", " 1 "] {
            assert!(enabled(Some(OsStr::new(value))), "{value}");
        }
    }

    #[test]
    fn nothing_is_written_while_every_frame_connects() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("log");
        let mut log = FrameLog::new(target.clone(), 8, 6);
        for index in 1..=50 {
            assert_eq!(log.record(index, &frame(index as u8), false), 0);
        }
        assert!(!target.exists());
    }

    #[test]
    fn a_frame_that_fails_to_connect_saves_the_frames_around_it() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("log");
        let mut log = FrameLog::new(target.clone(), 8, 6);
        for index in 1..=40 {
            log.record(index, &frame(index as u8), false);
        }
        // 第 41 張接不上：它和前面最多 29 張一起存。
        assert_eq!(log.record(41, &frame(41), true), 30);
        // 後面 5 張直接存，再後面的不存。
        for index in 42..=46 {
            assert_eq!(log.record(index, &frame(index as u8), false), 1, "{index}");
        }
        assert_eq!(log.record(47, &frame(47), false), 0);
        let names = files(&target);
        assert_eq!(names.len(), 36);
        assert_eq!(names.first().unwrap(), "000012.png");
        assert_eq!(names[34], "000046.png");
        assert_eq!(names[35], "unmatched.txt");
        assert_eq!(std::fs::read_to_string(target.join("unmatched.txt")).unwrap().trim(), "000041");
        assert_eq!(image::open(target.join("000041.png")).unwrap().to_rgba8(), frame(41));
    }

    #[test]
    fn one_capture_never_saves_more_than_the_file_limit() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("log");
        let mut log = FrameLog::new(target.clone(), 8, 6);
        for index in 1..=400 {
            log.record(index, &frame(index as u8), true);
        }
        let pngs = files(&target).into_iter().filter(|name| name.ends_with(".png")).count();
        assert_eq!(pngs, MAX_FILES);
    }

    /// 快到張數上限時，接不上的那一張一定要存到（留最新的、丟最舊的）。
    #[test]
    fn the_frame_that_failed_is_saved_even_when_the_limit_cuts_the_batch() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("log");
        let mut log = FrameLog::new(target.clone(), 8, 6);
        // 先存掉 70 張，再累積 29 張接得上的。
        for index in 1..=70 {
            log.record(index, &frame(index as u8), true);
        }
        for index in 71..=105 {
            log.record(index, &frame(index as u8), false);
        }
        let before = files(&target).into_iter().filter(|name| name.ends_with(".png")).count();
        let saved = log.record(106, &frame(106), true);
        assert_eq!(before + saved, MAX_FILES);
        assert!(target.join("000106.png").exists(), "the failing frame itself");
        let listed = std::fs::read_to_string(target.join("unmatched.txt")).unwrap();
        for index in listed.lines() {
            assert!(target.join(format!("{index}.png")).exists(), "{index} is listed but not saved");
        }
    }

    #[test]
    fn large_frames_keep_fewer_in_memory() {
        let log = FrameLog::new(PathBuf::from("unused"), 3840, 2160);
        assert_eq!(log.keep, MAX_RECENT_BYTES / (3840 * 2160 * 4));
        assert!(log.keep >= 2 && log.keep < MAX_RECENT);
    }
}
