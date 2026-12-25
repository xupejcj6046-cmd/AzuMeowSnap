//! Platform-independent recording policy and option validation.
//! Values define the stable recording/export contract across platforms.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RecordingOutputFormat {
    #[default]
    Mp4,
    Gif,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingOptions {
    #[serde(default)]
    pub output_format: RecordingOutputFormat,
    pub uses_countdown: bool,
    pub captures_system_audio: bool,
    pub captures_microphone: bool,
    #[serde(default)]
    pub microphone_device_id: Option<String>,
    pub shows_cursor: bool,
    pub highlights_clicks: bool,
    /// Show the pressed key combinations on screen while recording. The
    /// labels exist only in the live overlay; they are never stored.
    #[serde(default)]
    pub shows_keystrokes: bool,
    /// 錄 GIF 與短影片：GIF 最長幾秒，到了自動停止並存檔（只收 15／30／60）
    #[serde(default = "RecordingLimits::default_gif_seconds")]
    pub gif_limit_seconds: u32,
    /// MP4 最長幾分鐘（只收 5／10／30）
    #[serde(default = "RecordingLimits::default_mp4_minutes")]
    pub mp4_limit_minutes: u32,
}

/// Recording length caps and disk-space floors (spec 12/25 section 3).
pub struct RecordingLimits;

impl RecordingLimits {
    pub const GIF_SECONDS: [u32; 3] = [15, 30, 60];
    pub const MP4_MINUTES: [u32; 3] = [5, 10, 30];
    /// Warn before starting when a disk has less than this left.
    pub const WARN_FREE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
    /// Stop and save while recording when a disk drops below this.
    pub const STOP_FREE_BYTES: u64 = 500 * 1024 * 1024;
    /// A GIF above this gets a hint to convert again at a lower quality.
    pub const LARGE_GIF_BYTES: u64 = 20 * 1024 * 1024;

    pub fn default_gif_seconds() -> u32 { 30 }
    pub fn default_mp4_minutes() -> u32 { 10 }

    /// The cap in seconds for this recording.
    pub fn seconds(options: &RecordingOptions) -> f64 {
        match options.output_format {
            RecordingOutputFormat::Gif => f64::from(options.gif_limit_seconds),
            RecordingOutputFormat::Mp4 => f64::from(options.mp4_limit_minutes) * 60.0,
        }
    }

    /// Whether `elapsed` seconds of recording reached the cap.
    pub fn reached(options: &RecordingOptions, elapsed: f64) -> bool {
        elapsed.is_finite() && elapsed >= Self::seconds(options)
    }

    /// Seconds left before the cap, never negative.
    pub fn remaining(options: &RecordingOptions, elapsed: f64) -> f64 {
        if !elapsed.is_finite() { return Self::seconds(options); }
        (Self::seconds(options) - elapsed).max(0.0)
    }
}

impl Default for RecordingOptions {
    fn default() -> Self {
        Self {
            output_format: RecordingOutputFormat::Mp4,
            uses_countdown: true,
            captures_system_audio: false,
            captures_microphone: false,
            microphone_device_id: None,
            shows_cursor: true,
            highlights_clicks: false,
            shows_keystrokes: false,
            gif_limit_seconds: RecordingLimits::default_gif_seconds(),
            mp4_limit_minutes: RecordingLimits::default_mp4_minutes(),
        }
    }
}

impl RecordingOptions {
    /// Key labels become part of the saved pixels. Require a fresh opt-in
    /// for each recording, including after loading a preference from 1.7.2.
    pub fn preferences(&self) -> Self {
        let mut saved = self.normalized();
        saved.shows_keystrokes = false;
        saved
    }

    /// Keep a fixed preparation countdown and disable click highlighting when
    /// the cursor is hidden, including preferences saved by older versions.
    pub fn normalized(&self) -> Self {
        let mut normalized = self.clone();
        // Preparation always gives the user three seconds to return to the source.
        // Migrate older saved false values as well as direct IPC requests.
        normalized.uses_countdown = true;
        normalized.microphone_device_id = self.microphone_device_id.as_deref()
            .filter(|id| !id.is_empty()).map(str::to_owned);
        if !normalized.shows_cursor {
            normalized.highlights_clicks = false;
        }
        // Only the offered caps; anything else (old files, direct IPC) is the default.
        if !RecordingLimits::GIF_SECONDS.contains(&normalized.gif_limit_seconds) {
            normalized.gif_limit_seconds = RecordingLimits::default_gif_seconds();
        }
        if !RecordingLimits::MP4_MINUTES.contains(&normalized.mp4_limit_minutes) {
            normalized.mp4_limit_minutes = RecordingLimits::default_mp4_minutes();
        }
        normalized
    }
}

pub struct RecordingPolicy;

impl RecordingPolicy {
    pub const FRAMES_PER_SECOND: u32 = 30;
    pub const GIF_FRAMES_PER_SECOND: u32 = 12;
    pub const MAXIMUM_GIF_LONG_EDGE: u32 = 720;

    /// Mirrors `RecordingPolicy.evenDimension`.
    pub fn even_dimension(value: i64) -> i64 {
        let positive = value.max(2);
        if positive % 2 == 0 {
            positive
        } else {
            positive - 1
        }
    }

    /// Mirrors `RecordingPolicy.pixelDimension(points:backingScale:)`.
    pub fn pixel_dimension(points: f64, backing_scale: f64) -> i64 {
        Self::even_dimension((points * backing_scale.max(1.0)).round() as i64)
    }

    /// Mirrors `RecordingPolicy.highQualityBitRate(width:height:)`.
    pub fn high_quality_bit_rate(width: i64, height: i64) -> i64 {
        let pixel_based_rate = width
            .max(1)
            .saturating_mul(height.max(1))
            .saturating_mul(8);
        pixel_based_rate.clamp(4_000_000, 40_000_000)
    }

    /// Mirrors `RecordingPolicy.isGIFEligible(duration:)`.
    pub fn is_gif_eligible(duration: Option<f64>) -> bool {
        match duration {
            Some(d) => d.is_finite() && d > 0.0,
            None => false,
        }
    }

    /// Mirrors `RecordingPolicy.elapsedLabel(_:)`.
    pub fn elapsed_label(duration: f64) -> String {
        let total_seconds = if duration.is_finite() {
            duration.max(0.0).floor() as u64
        } else {
            0
        };
        let hours = total_seconds / 3600;
        let minutes = (total_seconds % 3600) / 60;
        let seconds = total_seconds % 60;
        if hours > 0 {
            format!("{hours}:{minutes:02}:{seconds:02}")
        } else {
            format!("{minutes:02}:{seconds:02}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recordings_stop_at_thirty_gif_seconds_or_ten_mp4_minutes_by_default() {
        let mp4 = RecordingOptions::default();
        assert_eq!(RecordingLimits::seconds(&mp4), 600.0);
        assert!(!RecordingLimits::reached(&mp4, 599.9));
        assert!(RecordingLimits::reached(&mp4, 600.0));
        let gif = RecordingOptions { output_format: RecordingOutputFormat::Gif, ..Default::default() };
        assert_eq!(RecordingLimits::seconds(&gif), 30.0);
        assert_eq!(RecordingLimits::remaining(&gif, 21.5), 8.5);
        assert_eq!(RecordingLimits::remaining(&gif, 45.0), 0.0);
        assert!(!RecordingLimits::reached(&gif, f64::NAN));
    }

    #[test]
    fn only_the_offered_caps_are_kept_and_old_files_get_the_defaults() {
        let old: RecordingOptions = serde_json::from_str(
            r#"{"outputFormat":"gif","usesCountdown":true,"capturesSystemAudio":false,"capturesMicrophone":false,"showsCursor":true,"highlightsClicks":false}"#,
        ).unwrap();
        assert_eq!((old.gif_limit_seconds, old.mp4_limit_minutes), (30, 10));
        for (gif, mp4, expected) in [(15, 5, (15, 5)), (60, 30, (60, 30)), (0, 0, (30, 10)), (45, 9999, (30, 10))] {
            let options = RecordingOptions { gif_limit_seconds: gif, mp4_limit_minutes: mp4, ..Default::default() }.normalized();
            assert_eq!((options.gif_limit_seconds, options.mp4_limit_minutes), expected);
        }
        let saved = RecordingOptions { gif_limit_seconds: 60, ..Default::default() }.preferences();
        assert_eq!(saved.gif_limit_seconds, 60, "the chosen cap is remembered");
    }

    #[test]
    fn even_dimension_keeps_even_and_floors_odd() {
        assert_eq!(RecordingPolicy::even_dimension(100), 100);
        assert_eq!(RecordingPolicy::even_dimension(101), 100);
        assert_eq!(RecordingPolicy::even_dimension(0), 2);
        assert_eq!(RecordingPolicy::even_dimension(-5), 2);
    }

    #[test]
    fn pixel_dimension_scales_and_floors_to_even() {
        assert_eq!(RecordingPolicy::pixel_dimension(500.0, 2.0), 1000);
        assert_eq!(RecordingPolicy::pixel_dimension(500.5, 2.0), 1000);
        assert_eq!(RecordingPolicy::pixel_dimension(1.0, 0.5), 2);
    }

    #[test]
    fn bit_rate_clamps_to_policy_range() {
        assert_eq!(
            RecordingPolicy::high_quality_bit_rate(1920, 1080),
            16_588_800
        );
        assert_eq!(RecordingPolicy::high_quality_bit_rate(100, 100), 4_000_000);
        assert_eq!(
            RecordingPolicy::high_quality_bit_rate(4000, 4000),
            40_000_000
        );
    }

    #[test]
    fn gif_eligibility_accepts_any_positive_duration() {
        assert!(RecordingPolicy::is_gif_eligible(Some(0.5)));
        assert!(RecordingPolicy::is_gif_eligible(Some(15.0)));
        assert!(RecordingPolicy::is_gif_eligible(Some(3_600.0)));
        assert!(!RecordingPolicy::is_gif_eligible(Some(0.0)));
        assert!(!RecordingPolicy::is_gif_eligible(None));
    }

    #[test]
    fn elapsed_label_formats_like_swift() {
        assert_eq!(RecordingPolicy::elapsed_label(0.0), "00:00");
        assert_eq!(RecordingPolicy::elapsed_label(65.9), "01:05");
        assert_eq!(RecordingPolicy::elapsed_label(3600.0), "1:00:00");
    }

    #[test]
    fn normalized_options_disable_highlights_without_cursor() {
        let options = RecordingOptions {
            shows_cursor: false,
            highlights_clicks: true,
            ..Default::default()
        };
        let normalized = options.normalized();
        assert!(!normalized.highlights_clicks);
    }

    #[test]
    fn recording_output_format_serializes_for_frontend_ipc() {
        let options = RecordingOptions {
            output_format: RecordingOutputFormat::Gif,
            ..Default::default()
        };
        let json = serde_json::to_value(options).unwrap();
        assert_eq!(json["outputFormat"], serde_json::json!("gif"));
        assert_eq!(
            serde_json::to_value(RecordingOutputFormat::Mp4).unwrap(),
            serde_json::json!("mp4")
        );
    }

    #[test]
    fn legacy_recording_options_default_to_mp4() {
        let options: RecordingOptions = serde_json::from_str(
            r#"{
                "usesCountdown": false,
                "capturesSystemAudio": true,
                "capturesMicrophone": true,
                "showsCursor": true,
                "highlightsClicks": false
            }"#,
        )
        .unwrap();

        assert_eq!(options.output_format, RecordingOutputFormat::Mp4);
        assert!(options.captures_system_audio);
        assert!(options.captures_microphone);
        assert_eq!(options.microphone_device_id, None);
        assert!(!options.shows_keystrokes, "preferences saved before keystroke display stay off");
        assert!(options.normalized().uses_countdown);
    }

    #[test]
    fn keystroke_display_is_opt_in_and_independent_of_the_pointer() {
        assert!(!RecordingOptions::default().shows_keystrokes);
        let options = RecordingOptions {
            shows_cursor: false,
            shows_keystrokes: true,
            ..Default::default()
        };
        assert!(options.normalized().shows_keystrokes);
        let saved = options.preferences();
        assert!(!saved.shows_keystrokes);
        assert_eq!(saved, RecordingOptions { shows_keystrokes: false, ..options.normalized() });
        let encoded = serde_json::to_string(&options).unwrap();
        assert!(encoded.contains("\"showsKeystrokes\":true"));
        assert_eq!(serde_json::from_str::<RecordingOptions>(&encoded).unwrap(), options);
    }

    #[test]
    fn selected_microphone_and_fixed_countdown_survive_preference_roundtrip() {
        let options = RecordingOptions {
            uses_countdown: false,
            microphone_device_id: Some("avfoundation:stable-device".into()),
            captures_microphone: false,
            ..Default::default()
        };
        let normalized = options.normalized();
        assert!(normalized.uses_countdown);
        assert_eq!(normalized.microphone_device_id.as_deref(), Some("avfoundation:stable-device"));
        assert!(!normalized.captures_microphone);
        let encoded = serde_json::to_string(&normalized).unwrap();
        let decoded: RecordingOptions = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, normalized);
        let empty = RecordingOptions { microphone_device_id: Some(String::new()), ..Default::default() };
        assert_eq!(empty.normalized().microphone_device_id, None);
    }

    #[test]
    fn gif_normalization_preserves_saved_audio_preferences() {
        let options = RecordingOptions {
            output_format: RecordingOutputFormat::Gif,
            captures_system_audio: true,
            captures_microphone: true,
            ..Default::default()
        };

        let normalized = options.normalized();
        assert!(normalized.captures_system_audio);
        assert!(normalized.captures_microphone);
    }
}
