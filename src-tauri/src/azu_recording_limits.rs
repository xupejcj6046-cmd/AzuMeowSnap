//! 錄 GIF 與短影片（規格 12/25 第 3 節）：長度上限、硬碟空間、自動停止的原因。
//! Kept apart from the upstream recording code so merges stay small.

use std::path::{Path, PathBuf};

pub use crate::core::policy::RecordingLimits;

/// Why a recording stopped by itself. The first stop wins; later ones see
/// the session already finalizing and do nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoStop {
    /// The GIF or MP4 length cap was reached.
    Limit,
    /// The temporary folder's or the library's disk dropped below 500 MB.
    LowDisk,
}

impl AutoStop {
    /// Completion title (an English key the toast translates).
    pub fn completion_title(self) -> &'static str {
        match self {
            AutoStop::Limit => "Reached the length limit. Your recording is saved.",
            AutoStop::LowDisk => "The disk is almost full, so the recording stopped and was saved.",
        }
    }
}

/// Bytes free for the current user on the disk holding `path`.
#[cfg(windows)]
pub fn free_bytes(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    // The folder may not exist yet; its nearest existing parent is on the same disk.
    let existing = path.ancestors().find(|candidate| candidate.exists())?;
    let wide: Vec<u16> = existing.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut available = 0u64;
    unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut available), None, None) }.ok()?;
    Some(available)
}

#[cfg(not(windows))]
pub fn free_bytes(_path: &Path) -> Option<u64> {
    None
}

/// The two places a recording writes to: the temporary folder while
/// recording, the library when it is saved (it may be on another disk).
pub fn recording_disks(library_root: Option<PathBuf>) -> Vec<PathBuf> {
    let mut disks = vec![std::env::temp_dir()];
    disks.extend(library_root);
    disks
}

/// The smallest free space among `disks`, if any could be read.
pub fn lowest_free(disks: &[PathBuf], free: impl Fn(&Path) -> Option<u64>) -> Option<u64> {
    disks.iter().filter_map(|disk| free(disk)).min()
}

/// What to do before starting, given the lowest free space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartSpace {
    Fine,
    /// Under 2 GB: start, but tell the user it may not fit.
    Warn,
    /// Under 500 MB: the recording would stop right away, so do not start.
    Refuse,
}

pub fn start_space(lowest: Option<u64>) -> StartSpace {
    match lowest {
        Some(free) if free < RecordingLimits::STOP_FREE_BYTES => StartSpace::Refuse,
        Some(free) if free < RecordingLimits::WARN_FREE_BYTES => StartSpace::Warn,
        // Unknown space (another platform, unreadable disk) never blocks recording.
        _ => StartSpace::Fine,
    }
}

/// Whether the clock should stop the recording now.
pub fn auto_stop(
    options: &crate::core::policy::RecordingOptions,
    elapsed: f64,
    lowest_free: Option<u64>,
) -> Option<AutoStop> {
    if RecordingLimits::reached(options, elapsed) {
        Some(AutoStop::Limit)
    } else if lowest_free.is_some_and(|free| free < RecordingLimits::STOP_FREE_BYTES) {
        Some(AutoStop::LowDisk)
    } else {
        None
    }
}

/// The hint added after a large GIF is saved.
pub fn large_gif_notice(bytes: u64) -> Option<&'static str> {
    (bytes > RecordingLimits::LARGE_GIF_BYTES)
        .then_some("This GIF is large. You can convert it again at a lower quality in the library.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::policy::{RecordingOptions, RecordingOutputFormat};

    const MB: u64 = 1024 * 1024;

    #[test]
    fn starting_warns_under_two_gigabytes_and_refuses_under_five_hundred_megabytes() {
        assert_eq!(start_space(Some(5 * 1024 * MB)), StartSpace::Fine);
        assert_eq!(start_space(Some(2 * 1024 * MB - 1)), StartSpace::Warn);
        assert_eq!(start_space(Some(500 * MB)), StartSpace::Warn);
        assert_eq!(start_space(Some(500 * MB - 1)), StartSpace::Refuse);
        assert_eq!(start_space(None), StartSpace::Fine, "unknown space never blocks");
    }

    #[test]
    fn the_fuller_of_the_two_disks_decides() {
        let disks = vec![PathBuf::from("C:/temp"), PathBuf::from("D:/library")];
        let free = |path: &Path| Some(if path.starts_with("C:/") { 300 * MB } else { 900 * MB });
        assert_eq!(lowest_free(&disks, free), Some(300 * MB));
        assert_eq!(lowest_free(&disks, |_| None), None);
        assert_eq!(recording_disks(None).len(), 1);
    }

    #[test]
    fn the_clock_stops_at_the_cap_or_when_a_disk_is_almost_full() {
        let gif = RecordingOptions { output_format: RecordingOutputFormat::Gif, gif_limit_seconds: 15, ..Default::default() };
        assert_eq!(auto_stop(&gif, 14.9, Some(10 * 1024 * MB)), None);
        assert_eq!(auto_stop(&gif, 15.0, Some(10 * 1024 * MB)), Some(AutoStop::Limit));
        assert_eq!(auto_stop(&gif, 3.0, Some(499 * MB)), Some(AutoStop::LowDisk));
        assert_eq!(auto_stop(&gif, 15.0, Some(1)), Some(AutoStop::Limit), "both at once: one reason, saved once");
        assert_eq!(auto_stop(&RecordingOptions::default(), 599.0, None), None);
    }

    #[test]
    fn only_gifs_over_twenty_megabytes_get_the_lower_quality_hint() {
        assert!(large_gif_notice(20 * MB).is_none());
        assert!(large_gif_notice(20 * MB + 1).unwrap().contains("lower quality"));
    }

    #[test]
    fn the_free_space_of_a_real_folder_can_be_read() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("not-yet").join("deeper");
        let here = free_bytes(dir.path());
        if cfg!(windows) {
            assert!(here.is_some_and(|bytes| bytes > 0));
            assert!(free_bytes(&missing).is_some(), "a folder that does not exist yet uses its parent");
        }
    }
}
