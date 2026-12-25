// AzuMeowSnap 接手 ShareX（12/25）：four more shortcut actions, one button that
// gives them their Print Screen combinations, release-to-finish and the front
// window captured without the selection screen.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
const shortcuts = read("../src/settings/ShortcutsSettings.tsx");
const setup = read("../src/settings/AzuPrintScreenSetup.tsx");
const overlay = read("../src/windows/OverlayWindow.tsx");
const ipc = read("../src/lib/ipc.ts");
const settingsRs = read("../src-tauri/src/shortcut_settings.rs");
const registration = read("../src-tauri/src/azu_registration.rs");
const lib = read("../src-tauri/src/lib.rs");
const windowCapture = read("../src-tauri/src/azu_window_capture.rs");
const commands = read("../src-tauri/src/commands.rs");

test("the four ShareX actions are listed and start unbound", () => {
  for (const [action, flag] of [["captureInstant", "--capture-instant"], ["captureWindow", "--capture-window"],
    ["recordMp4", "--record-mp4"], ["recordGif", "--record-gif"]]) {
    assert.match(shortcuts, new RegExp(`\\{ action: "${action}", [^\\n]*command: "kiri ${flag}" \\}`));
    assert.match(lib, new RegExp(`\\("${flag}", ShortcutAction::`));
  }
  assert.match(ipc, /\| "captureInstant" \| "captureWindow" \| "recordMp4" \| "recordGif";/);
  assert.match(settingsRs, /Self::CaptureInstant \| Self::CaptureWindow \| Self::RecordMp4 \| Self::RecordGif => return None,/);
  // A row with nothing to go back to shows no "Restore Default" button.
  assert.match(shortcuts, /const canReset = !setting\.isDefault \|\| \(setting\.status === "disabled" && setting\.defaultLabel !== null\);/);
  assert.match(ipc, /defaultLabel: string \| null;/);
});

test("Shift and Ctrl+Shift+Print Screen record like the record key, with MP4 or GIF picked", () => {
  assert.match(lib, /ShortcutAction::RecordMp4 => toggle_recording_as\(app, source, Some\(core::policy::RecordingOutputFormat::Mp4\)\),/);
  assert.match(lib, /ShortcutAction::RecordGif => toggle_recording_as\(app, source, Some\(core::policy::RecordingOutputFormat::Gif\)\),/);
  assert.match(overlay, /return format \? \{ \.\.\.options, usesCountdown: true, outputFormat: format \} : options;/);
  assert.match(overlay, /api\.getRecordingOptions\(\)\.then\(\(options\) => setRecordOptions\(withLaunchFormat\(options, launchFormatRef\.current\)\)\)/);
});

test("Ctrl+Print Screen finishes on release, once the release has chosen an area", () => {
  assert.match(lib, /ShortcutAction::CaptureInstant => \{[\s\S]*?finish_on_release: true/);
  assert.match(overlay, /if \(finishOnReleaseRef\.current && modeRef\.current === "screenshot"\s*&& selectionRef\.current && isValidSelection\(selectionRef\.current, 3\)\) \{\s*finishOnReleaseRef\.current = false;\s*setFinishAfterRelease\(true\);/);
  assert.match(overlay, /if \(!finishAfterRelease \|\| !selection \|\| phase !== "selecting"\) return;\s*setFinishAfterRelease\(false\);\s*void complete\(\);/);
  assert.match(overlay, /context\?\.launch\?\.finishOnRelease\s*\? t\("Drag or click a window: it is saved and copied when you let go   ·   Esc to cancel"\)/);
  // A failed start must not leave the launch behind for the next ordinary capture.
  assert.match(lib, /state\.capture\.lock\(\)\.unwrap\(\)\.pending_launch = state::CaptureLaunch::default\(\);/);
  assert.match(commands, /let launch = std::mem::take\(&mut app\.state::<AppState>\(\)\.capture\.lock\(\)\.unwrap\(\)\.pending_launch\);/);
});

test("Alt+Print Screen saves the front window without the selection screen", () => {
  assert.match(lib, /ShortcutAction::CaptureWindow => \{\s*cancel_delayed_capture\(app\);\s*azu_window_capture::schedule\(app, source\);/);
  assert.match(windowCapture, /if !may_start\(capture_open, scroll_active\) \{/);
  assert.match(windowCapture, /let Some\(permit\) = state\.capture_schedule\.try_begin\(\) else \{/);
  // No window in front: the key still does something.
  assert.match(windowCapture, /Ok\(false\) => \{[\s\S]*?crate::schedule_capture_start\(&app, source\);/);
  // Same copy-and-save as Enter, so the library, clipboard and saved card match.
  assert.match(commands, /copy_and_save_capture\(app, &state, png, pixel_size, title, None, monitor\)/);
  assert.match(commands, /copy_and_save_capture\(app, state, png, pixel_size, session\.source_application\.clone\(\),\s*editable_project, completion_monitor\)/);
});

test("one button takes over the ShareX keys and Restore Previous Setup puts them back", () => {
  assert.match(setup, /onClick=\{\(\) => void run\(api\.azuTakeOverSharexKeys\)\}>\{t\("Take Over Keys"\)\}<\/button>/);
  assert.match(ipc, /azuTakeOverSharexKeys: \(\) => invoke<AzuRegistrationStatusDto>\("azu_take_over_sharex_keys"\),/);
  assert.match(registration, /\(ShortcutAction::CaptureInstant, "control\+PrintScreen"/);
  assert.match(registration, /\(ShortcutAction::CaptureWindow, "alt\+PrintScreen"/);
  assert.match(registration, /\(ShortcutAction::RecordMp4, "shift\+PrintScreen"/);
  assert.match(registration, /\(ShortcutAction::RecordGif, "shift\+control\+PrintScreen"/);
  assert.match(registration, /ShareX/);
  assert.match(lib, /azu_registration::azu_take_over_sharex_keys,/);
});
