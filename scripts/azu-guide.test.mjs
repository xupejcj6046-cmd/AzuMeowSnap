// AzuMeowSnap: first-start guide and ⓘ help (series spec 2-1, 2-2).
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";
import test from "node:test";
import ts from "typescript";

const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
const source = read("../src/settings/AzuGuide.tsx");
const zhHant = JSON.parse(read("../src/i18n/zh-Hant.json"));
const zhHans = JSON.parse(read("../src/i18n/zh-Hans.json"));
const en = JSON.parse(read("../src/i18n/en.json"));

function load() {
  const exports = {};
  const code = ts.transpileModule(source, { compilerOptions: {
    module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022, jsx: ts.JsxEmit.ReactJSX,
  } }).outputText;
  vm.runInNewContext(code, { exports, window: {}, localStorage: {},
    require: (path) => (path === "../i18n" ? { t: (s) => s } : {}) });
  return exports;
}

test("the guide opens by itself only for an empty library that has not seen it", () => {
  const { shouldAutoOpen } = load();
  assert.equal(shouldAutoOpen(true, false), true);
  assert.equal(shouldAutoOpen(false, false), false, "people with captures keep their window");
  assert.equal(shouldAutoOpen(true, true), false);
});

test("four short steps, written in Traditional and Simplified Chinese and English", () => {
  const { GUIDE_STEPS } = load();
  assert.equal(GUIDE_STEPS.length, 4);
  for (const step of GUIDE_STEPS) {
    assert.ok(step in en, step);
    assert.ok(zhHant[step] && zhHant[step] !== step, `zh-Hant: ${step}`);
    assert.ok(zhHans[step] && zhHans[step] !== step && zhHans[step] !== zhHant[step], `zh-Hans: ${step}`);
  }
  for (const word of ["關聯", "登錄", "快取", "解碼", "OCR"]) {
    assert.ok(!GUIDE_STEPS.some((step) => zhHant[step].includes(word)), word);
  }
});

test("seen is kept in this window's storage, not in the exported settings", () => {
  const { GUIDE_SEEN_KEY } = load();
  assert.match(source, /localStorage\.setItem\(GUIDE_SEEN_KEY/);
  assert.ok(!read("../src-tauri/src/azu_settings_transfer.rs").includes(GUIDE_SEEN_KEY));
  assert.ok(!/guide/i.test(read("../src-tauri/src/azu_settings_transfer.rs")));
});

test("keys stop at the open guide so nothing happens in the library behind it", () => {
  const { guardGuideKey } = load();
  const inside = {};
  const dialog = { contains: (node) => node === inside };
  const press = (key, extra = {}) => {
    const event = { key, target: inside, ctrlKey: false, metaKey: false, altKey: false, ...extra,
      prevented: false, stopped: false,
      preventDefault() { this.prevented = true; }, stopPropagation() { this.stopped = true; } };
    let closed = false;
    guardGuideKey(event, dialog, () => { closed = true; });
    return { ...event, closed };
  };
  for (const [key, extra] of [["v", { ctrlKey: true }], ["f", { ctrlKey: true }], ["Delete", {}], ["ArrowRight", {}], ["a", { metaKey: true }]]) {
    const r = press(key, extra);
    assert.ok(r.prevented && r.stopped && !r.closed, key);
  }
  const esc = press("Escape");
  assert.ok(esc.closed && esc.stopped);
  for (const key of ["Tab", "Enter", " "]) {
    const r = press(key);
    assert.ok(!r.prevented && !r.stopped, `${key} reaches the guide's own buttons`);
  }
  const outside = press("Enter", { target: {} });
  assert.ok(outside.prevented && outside.stopped, "Enter outside the guide does nothing behind it");
  assert.match(source, /addEventListener\("keydown", onKey, true\)/, "listens before the library does");
  assert.match(source, /useDialogFocusTrap/);
});

test("a library that failed to load or is moving is not taken for an empty one", () => {
  const library = read("../src/windows/LibraryWindow.tsx");
  const prop = library.match(/<AzuGuide libraryEmpty=\{([\s\S]*?)\} \/>/)?.[1] ?? "";
  for (const need of ["!libraryStatusError", 'libraryStatus?.availability === "ready"', "assetsMatchScope", "!loadingAssets"]) {
    assert.ok(prop.includes(need), need);
  }
});

test("the library window hosts the guide and General settings can open it again", () => {
  assert.match(read("../src/windows/LibraryWindow.tsx"), /<AzuGuide libraryEmpty=/);
  const settings = read("../src/settings/SettingsView.tsx");
  assert.match(settings, /<AzuGuideSettingRow \/>\s*<AzuSettingsTransfer \/>/);
});

test("the azu sections carry an ⓘ with a translated sentence", () => {
  for (const file of ["AzuUploadSettings", "AzuSettingsTransfer", "AzuErrorReport"]) {
    const text = read(`../src/settings/${file}.tsx`).match(/<AzuInfoTip text="([^"]+)"/)?.[1];
    assert.ok(text, file);
    assert.ok(zhHant[text] && zhHant[text] !== text, `zh-Hant: ${file}`);
    assert.ok(zhHans[text] && zhHans[text] !== text, `zh-Hans: ${file}`);
  }
});
