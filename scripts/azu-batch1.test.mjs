// AzuMeowSnap 第一批（12/29）：文字辨識（Windows 內建）打開入口、橢圓框、
// 重截上次的區域。中文去空格的單元測試在 Rust（src-tauri/src/ocr/cjk_spacing.rs）。
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import ts from "typescript";
import * as project from "../src/annotation/project.js";
import * as crop from "../src/annotation/crop.js";

const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
const languages = ["en", "zh-Hans", "zh-Hant", "ja", "de", "ko", "fr", "ru", "es", "pt-BR", "it", "th", "vi", "id", "tr", "pl", "nl", "uk"];
const dictionaries = Object.fromEntries(languages.map((language) => [language, JSON.parse(read(`../src/i18n/${language}.json`))]));
const translated = (key) => {
  for (const language of languages) assert.ok(dictionaries[language][key], `${language}: ${key}`);
  assert.notEqual(dictionaries["zh-Hant"][key], key, `zh-Hant translates ${key}`);
};

const moduleUrl = (text) => `data:text/javascript;base64,${Buffer.from(text).toString("base64")}`;
const compiled = new Map();
function compile(relative) {
  if (compiled.has(relative)) return compiled.get(relative);
  let source = ts.transpileModule(readFileSync(new URL(relative, import.meta.url), "utf8"), {compilerOptions: {
    target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext,
  }}).outputText;
  source = source.replace(/from "(\.\/[^"]+)"/g, (_match, specifier) => {
    const extension = /\.[a-z]+$/.test(specifier) ? "" : ".ts";
    return `from ${JSON.stringify(compile(new URL(specifier + extension, new URL(relative, import.meta.url)).href))}`;
  });
  const url = moduleUrl(source);
  compiled.set(relative, url);
  return url;
}
const model = await import(compile("../src/annotation/model.ts"));

const css = read("../src/styles/design-system.css");
const library = read("../src/windows/LibraryWindow.tsx");
const viewer = read("../src/windows/ViewerWindow.tsx");
const overlay = read("../src/windows/OverlayWindow.tsx");
const editor = read("../src/windows/EditorWindow.tsx");
const shortcuts = read("../src/settings/ShortcutsSettings.tsx");
const ipc = read("../src/lib/ipc.ts");
const panel = read("../src/ocr/OcrResultPanel.tsx");
const lib = read("../src-tauri/src/lib.rs");
const settingsRs = read("../src-tauri/src/shortcut_settings.rs");
const ocrRs = read("../src-tauri/src/ocr.rs");
const ocrCommands = read("../src-tauri/src/ocr_commands.rs");
const commands = read("../src-tauri/src/commands.rs");
const captureAgain = read("../src-tauri/src/azu_capture_again.rs");
const buildRs = read("../src-tauri/build.rs");
const tauriConf = JSON.parse(read("../src-tauri/tauri.conf.json"));

// ---------------------------------------------------------------- 文字辨識

test("text recognition is back in the capture screen, the library and the viewer", () => {
  assert.ok(!/lucide-scan-text/.test(css), "the capture mode, toolbar and library buttons are no longer hidden");
  assert.ok(!/data-action="ocr"/.test(css), "the OCR shortcut row is shown");
  assert.match(library, /\{asset\.kind === "image" && \(!showingTrash \|\| asset\.ocrText != null\) && <MenuRow\s+icon="text\.viewfinder"/);
  assert.match(viewer, /\{state\.asset\.kind === "image" && !state\.asset\.trashedAt && <button[^>]*onClick=\{\(\) => setOcrOpen\(true\)\}/);
  // The hotkey is claimed again and opens the selection screen in OCR mode.
  assert.ok(!/AzuMeowSnap still hides OCR/.test(settingsRs + lib));
  assert.match(lib, /ShortcutAction::Ocr => \{\s*cancel_delayed_capture\(app\);\s*schedule_capture_mode\(app, source, state::CaptureMode::Ocr\);/);
});

test("only Windows' own recognizer is used: no engine download, remote OCR stays out of reach", () => {
  // The settings tab with the bundled model and remote services stays hidden.
  assert.match(css, /#settings-tab-ocr \{\s*display: none !important;\s*\}/);
  assert.deepEqual(tauriConf.bundle.resources, {}, "no OCR runtime is packaged");
  assert.match(buildRs, /AZUSNAP_WITH_OCR/, "the engine download still needs AZUSNAP_WITH_OCR=1");
  // Without the bundled runtime the system recognizer is the fallback.
  assert.match(ocrRs, /Err\(_\) => \{\s*log::debug!\("Bundled OCR unavailable; using the local system recognizer"\);\s*native\(\)/);
});

test("Windows OCR picks the profile language first and explains a missing language instead of failing silently", () => {
  assert.match(ocrRs, /OcrEngine::TryCreateFromUserProfileLanguages\(\)/);
  assert.match(ocrRs, /OcrEngine::AvailableRecognizerLanguages\(\)/);
  assert.match(ocrRs, /Err\(NoRecognitionLanguage\.into\(\)\)/);
  // Each line drops the spaces between Chinese characters; all-English lines that the
  // Chinese reader glued together are read again with the installed English reader.
  assert.match(ocrRs, /Ok\(cjk_spacing::merge_english_lines\(&lines, &english\)\.join\("\\n"\)\)/);
  const rust = ocrRs.match(/pub const NO_LANGUAGE_MESSAGE: &str = "([^"]+)";/)?.[1];
  const ts = panel.match(/export const OCR_NO_LANGUAGE = "([^"]+)";/)?.[1];
  assert.ok(rust && rust === ts, "the backend and the panel use the same sentence");
  translated(rust);
  assert.match(dictionaries["zh-Hant"][rust], /設定 > 時間與語言 > 語言與地區/);
  // Every local path reports the reason, not only "failed".
  assert.equal((ocrCommands.match(/crate::ocr::failure_message\(&error\)/g) ?? []).length, 3);
  assert.ok(!/"Local OCR failed\."\.into\(\)\)\s*\n\s*\}\s*\n\s*Err\(error\) => \{\s*log::error!\("local OCR worker/.test(ocrCommands));
  assert.match(overlay, /setOcrError\(String\(error\) === OCR_NO_LANGUAGE \? OCR_NO_LANGUAGE : "Text Recognition Failed"\)/);
  // The panel shows the message under the "failed" title, translated.
  assert.match(panel, /\{error && error !== title && <p className="ocr-result__message" role="alert">\{t\(error\)\}<\/p>\}/);
});

test("the result can be partly selected and copied, or copied whole", () => {
  const panelCss = read("../src/ocr/ocr-result-panel.css");
  assert.match(panelCss, /user-select: text;/);
  // Ctrl+C in the result phase is left to the browser (selected text), not the capture.
  assert.match(overlay, /if \(phaseRef\.current === "qr-result" \|\| phaseRef\.current === "ocr-result"\) return;/);
  assert.match(panel, /\{t\("Copy Text"\)\}/);
});

test("Traditional Chinese text recognition words are short and Taiwanese", () => {
  const zh = dictionaries["zh-Hant"];
  assert.equal(zh["Release to recognize text"], "放開滑鼠開始辨識");
  assert.equal(zh["No Text Found"], "沒有找到文字");
  assert.equal(zh["Recognize Text Locally"], "辨識文字");
  for (const key of ["Release to recognize text", "No Text Found", "Local OCR failed.", "Local OCR"]) {
    assert.ok(!/松開|未找到|OCR/.test(zh[key]), `${key}: ${zh[key]}`);
  }
});

// ---------------------------------------------------------------- 橢圓框

const ellipse = {kind: "ellipse", id: 7, rect: {x: 100, y: 100, width: 200, height: 100}, color: "cherry", width: 4};
const bounds = {x: 0, y: 0, width: 640, height: 360};

test("an ellipse is chosen by its ring or inside, not by the empty corners of its box", () => {
  assert.equal(model.markIndexAt([ellipse], {x: 200, y: 150}), 0, "center");
  assert.equal(model.markIndexAt([ellipse], {x: 300, y: 150}), 0, "right edge");
  assert.equal(model.markIndexAt([ellipse], {x: 104, y: 104}), null, "box corner outside the ring");
  assert.equal(model.markIndexAt([ellipse], {x: 400, y: 150}), null);
});

test("an ellipse moves, resizes and restyles like a rectangle, inside the picture", () => {
  assert.deepEqual(model.selectionBounds(ellipse), ellipse.rect);
  const moved = model.translateMark(ellipse, {x: 1000, y: -1000}, bounds);
  assert.deepEqual(moved.rect, {x: 440, y: 0, width: 200, height: 100}, "stops at the edges");
  const resized = model.resizeAnnotationMark(ellipse, "bottomRight", {x: 340, y: 260}, bounds);
  assert.equal(resized.kind, "ellipse");
  assert.deepEqual(resized.rect, {x: 100, y: 100, width: 240, height: 160});
  const styled = model.applyAnnotationAppearance(ellipse, {colorPreset: "blue", shapeWidth: 8, penWidth: 2});
  assert.equal(styled.color, "blue");
  assert.equal(styled.width, 8, "uses the shape line width, like a rectangle");
});

test("Shift draws a circle (and a square) that never leaves the picture", () => {
  const start = {x: 100, y: 100};
  assert.deepEqual(model.dragShapeRect(start, {x: 300, y: 150}, false, bounds), {x: 100, y: 100, width: 200, height: 50});
  assert.deepEqual(model.dragShapeRect(start, {x: 300, y: 150}, true, bounds), {x: 100, y: 100, width: 200, height: 200});
  assert.deepEqual(model.dragShapeRect(start, {x: 40, y: 0}, true, bounds), {x: 0, y: 0, width: 100, height: 100},
    "up and to the left, cut to the room there is");
  assert.deepEqual(model.dragShapeRect({x: 600, y: 300}, {x: 640, y: 360}, true, bounds), {x: 600, y: 300, width: 40, height: 40});
});

test("saved documents keep an ellipse, crop moves it, and a broken one is rejected", () => {
  const document = {schemaVersion: 1, canvas: {width: 640, height: 360}, sourcePixels: {width: 640, height: 360}, marks: [ellipse]};
  assert.deepEqual(project.parseAnnotationDocument(document).marks, [ellipse]);
  for (const broken of [{...ellipse, width: 0}, {...ellipse, width: -2}, {...ellipse, fill: "red"}, {...ellipse, rect: {x: 0, y: 0, width: Infinity, height: 4}}]) {
    assert.throws(() => project.parseAnnotationDocument({...document, marks: [broken]}), JSON.stringify(broken));
  }
  const cropped = crop.cropAnnotationDocument(document, {x: 50, y: 50, width: 400, height: 300});
  assert.equal(cropped.document.marks[0].kind, "ellipse");
  assert.deepEqual(cropped.document.marks[0].rect, {x: 50, y: 50, width: 200, height: 100});
});

test("the ellipse is drawn as an outline with the mark's color and width", async () => {
  const calls = [];
  const ctx = new Proxy({}, {
    get: (target, name) => name in target ? target[name] : (...args) => calls.push([name, ...args]),
    set: (target, name, value) => { target[name] = value; calls.push([`set ${String(name)}`, value]); return true; },
  });
  const previousDocument = globalThis.document;
  globalThis.document = {createElement: () => ({getContext: () => ctx})};
  try {
    const {drawMark} = await import(compile("../src/annotation/render.ts"));
    drawMark(ellipse, {ctx, exporting: true, scaleX: 2, scaleY: 2}, ctx);
  } finally { globalThis.document = previousDocument; }
  const ellipseCall = calls.find(([name]) => name === "ellipse");
  assert.deepEqual(ellipseCall, ["ellipse", 400, 300, 200, 100, 0, 0, Math.PI * 2]);
  assert.ok(calls.some(([name, value]) => name === "set lineWidth" && value === 8));
  assert.ok(calls.some(([name, value]) => name === "set strokeStyle" && value === "#FA476E"));
  assert.ok(calls.some(([name]) => name === "stroke"));
});

test("both toolbars offer the ellipse beside the rectangle, with the O key", () => {
  for (const source of [overlay, editor]) {
    assert.match(source, /\{ tool: "rectangle", icon: "rectangle\.dashed", title: "Rectangle \(R\)", shortcut: "R" \},\s*\{ tool: "ellipse", icon: "circle\.dashed", title: "Ellipse \(O\)", shortcut: "O" \},/);
    assert.match(source, /r: "rectangle",\s*o: "ellipse",/);
  }
  assert.match(shortcuts, /\["Rectangle", \["R"\]\], \["Ellipse", \["O"\]\]/);
  const canvas = read("../src/annotation/AnnotationCanvas.tsx");
  assert.equal((canvas.match(/dragShapeRect\(start, p, e\.shiftKey,/g) ?? []).length, 2, "the preview and the saved mark both follow Shift");
  for (const key of ["Ellipse (O)", "Hold Shift to draw a circle.", "Hold Shift to draw a square."]) translated(key);
  assert.equal(dictionaries["zh-Hant"]["Ellipse (O)"], "橢圓 (O)");
});

// ---------------------------------------------------------------- 重截上次的區域

test("capture the same area again is a shortcut, a tray item and a command-line flag", () => {
  assert.match(settingsRs, /Self::CaptureAgain => Code::KeyA,/);
  assert.match(settingsRs, /Self::CaptureAgain => "kiri --capture-again",/);
  assert.match(lib, /\("--capture-again", ShortcutAction::CaptureAgain\)/);
  assert.match(lib, /ShortcutAction::CaptureAgain => \{\s*cancel_delayed_capture\(app\);\s*azu_capture_again::schedule\(app, source\);/);
  assert.match(lib, /"capture-again" => \{\s*cancel_delayed_capture\(app\);\s*azu_capture_again::schedule\(app, "tray"\);/);
  assert.match(lib, /Menu::with_items\(app, &\[&open_library, &capture, &capture_again, &delayed, &record, &record_again, &quit\]\)/);
  assert.match(shortcuts, /\{ action: "captureAgain", title: "Capture the Same Area Again", [^\n]*command: "kiri --capture-again" \}/);
  assert.match(ipc, /export type ShortcutAction = "capture" \| "captureAgain" \|/);
});

test("the tray item matches each complete UI dictionary", () => {
  const start = lib.indexOf("fn capture_again_menu_label(");
  assert.ok(start > 0);
  const block = lib.slice(start, lib.indexOf("\n}\n", start));
  const key = "Capture the Same Area Again";
  translated(key);
  assert.equal(dictionaries["zh-Hant"][key], "重截上次的範圍");
  for (const language of languages) {
    const value = JSON.stringify(dictionaries[language][key]);
    if (language === "en") assert.ok(block.includes(`_ => ${value},`));
    else assert.ok(block.includes(`${language === "zh-Hans" ? '"zh-Hans" | "zh-CN"' : `"${language}"`} => ${value},`), language);
  }
});

test("a confirmed selection is remembered; nothing saved or a changed screen opens the selection screen with a reason", () => {
  assert.match(commands, /crate::azu_capture_again::save\(&app, &crate::azu_record_again::LastRecordingArea::new\(\s*identity, display\.display_id, display\.screen_frame, &staged\.selection\)\);/);
  assert.match(captureAgain, /crate::schedule_capture_with_notice\(&app, source, notice\);/);
  assert.match(captureAgain, /crate::commands::save_window_capture\(app, &png, \(area\.2, area\.3\), title, monitor\)/,
    "saved, copied and announced like Enter");
  for (const name of ["NOTHING_SAVED", "LAYOUT_CHANGED", "CAPTURE_FAILED"]) {
    const key = captureAgain.match(new RegExp(`pub const ${name}: &str = "([^"]+)";`))?.[1];
    assert.ok(key, name);
    translated(key);
  }
  // The selection screen shows the reason above nothing else changing.
  assert.match(ipc, /notice\?: string;/);
  assert.match(overlay, /!selection && mode === "screenshot" && context\?\.launch\?\.notice && \(\s*<HintLabel text=\{t\(context\.launch\.notice\)\}/);
  translated("Captures the area you chose last time, without choosing it again.");
});

// ---------------------------------------------------------------- 審查修正（12/29）

test("capture again waits until the closing selection screen is gone (review B9)", () => {
  assert.match(captureAgain, /let capture_open = state\.capture\.lock\(\)\.unwrap\(\)\.session\.is_some\(\)\s*\|\| state\.pending_capture_completion\.lock\(\)\.unwrap\(\)\.is_some\(\);/);
});

test("a capture that was taken but not saved says so instead of reopening the selection (review B3)", () => {
  const key = captureAgain.match(/pub const SAVE_FAILED: &str = "([^"]+)";/)?.[1];
  assert.ok(key);
  translated(key);
  assert.match(captureAgain, /if let Failure::Save \{ copied: false, \.\. \} = failure \{\s*crate::state::emit_notice\(app, SAVE_FAILED\.into\(\)/);
  assert.match(commands, /pub\(crate\) struct WindowCaptureSaveFailure \{\s*pub message: String,\s*pub copied: bool,\s*\}/);
});

test("English re-reading is only for Chinese and Japanese, with a time limit (review A2, B5)", () => {
  assert.match(ocrRs, /\["zh", "ja"\]\.iter\(\)\.any\(/);
  assert.ok(!/\["zh", "ja", "ko"\]/.test(ocrRs), "Korean is never re-read in English");
  assert.match(ocrRs, /let read = run_with_timeout\(ENGLISH_READING_TIMEOUT, move \|\|/);
});
