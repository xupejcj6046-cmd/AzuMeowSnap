// AzuMeowSnap 錄 GIF 與短影片: the ways into a recording from the library and
// the selection screen (spec section 2, "沿用上次範圍直接錄" and "新手指引").
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
const library = read("../src/windows/LibraryWindow.tsx");
const overlay = read("../src/windows/OverlayWindow.tsx");
const lib = read("../src-tauri/src/lib.rs");
const ipc = read("../src/lib/ipc.ts");
const css = read("../src/styles/design-system.css");
const locales = ["zh-Hant", "zh-Hans", "en"].map((name) => [name, JSON.parse(read(`../src/i18n/${name}.json`))]);

test("the small arrow beside Record offers recording the same area again", () => {
  assert.match(library, /className="kiri-button kiri-button--secondary azu-record-more"[^>]*aria-haspopup="menu"[^>]*aria-expanded=\{recordMenuOpen\}/);
  assert.match(library, /<MenuRow icon="record\.circle" label=\{t\("Record the Same Area Again"\)\} onClick=\{\(\)=>\{ setRecordMenuOpen\(false\); void startRecording\(true\); \}\}\/>/);
  assert.match(library, /className="kiri-button kiri-button--secondary azu-record-button"[^>]*onClick=\{\(\)=>\{ setRecordMenuOpen\(false\); void startRecording\(\); \}\}/);
  assert.match(ipc, /azuStartRecording: \(sameArea = false\) => invoke<void>\("azu_start_recording", \{ sameArea \}\)/);
  assert.match(css, /\.azu-record-menu \{ position: absolute;/);
});

test("the arrow's menu closes on Escape or a click elsewhere", () => {
  assert.match(library, /if \(!recordSplitRef\.current\?\.contains\(event\.target as Node\)\) setRecordMenuOpen\(false\);/);
  assert.match(library, /if \(event\.key === "Escape"\) setRecordMenuOpen\(false\);/);
});

test("only an idle press records the same area; while recording the library button still stops", () => {
  const command = lib.slice(lib.indexOf("fn azu_start_recording("), lib.indexOf("fn dispatch_shortcut_action("));
  assert.match(command, /if window\.label\(\) != "library"/);
  assert.match(command, /if same_area == Some\(true\) && recording_is_idle\(&app\) \{\s*azu_record_again::record_same_area_again\(&app, "library-arrow"\);\s*\} else \{\s*toggle_recording\(&app, "library-button"\);/);
  assert.match(lib, /fn recording_is_idle\(app: &tauri::AppHandle\) -> bool \{[\s\S]*?== RecordPress::Start\)/);
});

test("the first recording area hint says to press Start Recording, until an area was chosen once", () => {
  assert.match(overlay, /const \[firstRecordHint\] = useState\(\(\) => !recordHintSeen\(\)\);/);
  assert.match(overlay, /if \(mode === "record" && selection\) markRecordHintSeen\(\);/);
  assert.match(overlay, /firstRecordHint\s*\? t\("Drag over the area to record, then press Start Recording   ·   Esc to cancel"\)\s*: t\("Drag to choose a recording area   ·   Click a window   ·   Esc to cancel"\)/);
  // Storage that fails never blocks the overlay; it just keeps the usual hint.
  assert.match(overlay, /try \{ return localStorage\.getItem\(RECORD_HINT_SEEN_KEY\) === "1"; \} catch \{ return true; \}/);
});

test("the new words are translated", () => {
  for (const key of ["More ways to record", "Starts in 3 seconds with the last area and settings. The first time, choose an area.",
    "Drag over the area to record, then press Start Recording   ·   Esc to cancel"]) {
    for (const [name, table] of locales) {
      assert.ok(table[key], `${name}: ${key}`);
      if (name !== "en") assert.notEqual(table[key], key, `${name}: ${key}`);
    }
  }
});
