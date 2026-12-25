// AzuMeowSnap: fixes from the new-user test of 12/25 (a new user could not find
// how to take a screenshot or how to save one).
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
const library = read("../src/windows/LibraryWindow.tsx");
const guide = read("../src/settings/AzuGuide.tsx");
const lib = read("../src-tauri/src/lib.rs");
const ipc = read("../src/lib/ipc.ts");
const zhHant = JSON.parse(read("../src/i18n/zh-Hant.json"));
const zhHans = JSON.parse(read("../src/i18n/zh-Hans.json"));

const translated = (key) => {
  assert.ok(zhHant[key] && zhHant[key] !== key, `zh-Hant: ${key}`);
  assert.ok(zhHans[key] && zhHans[key] !== key, `zh-Hans: ${key}`);
};

test("the first guide step teaches the button and the shortcut, Print Screen only as an option", () => {
  const first = guide.match(/GUIDE_STEPS = \[\s*"([^"]+)"/)?.[1] ?? "";
  assert.match(first, /^Press Take a Screenshot/);
  assert.ok(first.indexOf("shortcut") < first.indexOf("Print Screen"), "the shortcut comes before Print Screen");
  translated(first);
  assert.ok(zhHant[first].startsWith("按這個視窗上方的「截圖」"));
});

test("the library has a Screenshot button, also on the empty page, that starts a capture", () => {
  assert.match(library, /className="kiri-button kiri-button--primary"[^>]*onClick=\{\(\)=>void startCapture\(\)\}/);
  assert.match(library, /<EmptyState[\s\S]*?onCapture=\{\(\) => void startCapture\(\)\}/);
  assert.match(library, /\{!isTrashEmpty && \([\s\S]*?onClick=\{onCapture\}[\s\S]*?\{t\("Take a Screenshot"\)\}/);
  assert.match(library, /const startCapture = useCallback\(async \(\) => \{\s*try \{ await api\.azuStartCapture\(\); \}/);
  assert.ok(!library.includes('t("Choose Screenshot or Record, then select the region you need.")'),
    "the empty page no longer points at buttons that are not there");
  assert.match(ipc, /azuStartCapture: \(\) => invoke<void>\("azu_start_capture"\)/);
  for (const key of ["Take a Screenshot", "Press Take a Screenshot, then drag over the part of the screen you want.",
    "Couldn't start the screenshot. Try the shortcut instead."]) translated(key);
});

test("the backend command is the tray's capture, only for the library window", () => {
  const command = lib.match(/fn azu_start_capture\([\s\S]*?\n\}/)?.[0] ?? "";
  assert.match(command, /window\.label\(\) != "library"/);
  assert.match(command, /cancel_delayed_capture\(&app\);\s*schedule_capture_start\(&app, "library-button"\);/);
  assert.match(lib, /generate_handler!\[[\s\S]*?\bazu_start_capture,/);
});

test("a capture card can save a copy to a folder, never over an existing file", () => {
  const row = library.match(/\{!showingTrash && asset\.ocrText == null && <MenuRow[\s\S]*?\/>\}/)?.[0] ?? "";
  assert.match(row, /label=\{t\("Save a Copy to a Folder…"\)\}/);
  assert.match(row, /saveCopy\(asset\.id\)/);
  assert.match(library, /api\.exportSelectedAssets\(\[id\]\)/);
  assert.match(library, /showLocalNotice\(t\("Saved a copy in the folder you chose"\)\)/);
  // The export keeps an existing file and writes "name (2).png" instead.
  assert.match(read("../src-tauri/src/batch_export.rs"), /fn existing_file_is_never_overwritten/);
  for (const key of ["Save a Copy to a Folder…", "Saved a copy in the folder you chose",
    "Couldn't save a copy there. Try another folder."]) translated(key);
});

test("the ⓘ bubble opens to the right, so it is not cut off at the left edge", () => {
  const css = read("../src/settings/azu-guide.css");
  const bubble = css.match(/\.azu-info__bubble \{([\s\S]*?)\}/)?.[1] ?? "";
  assert.match(bubble, /left: -6px;/);
  assert.ok(!/translateX\(-50%\)/.test(bubble), "not centred on the mark");
  assert.match(bubble, /max-width: min\(300px, calc\(100vw - 48px\)\);/);
});
