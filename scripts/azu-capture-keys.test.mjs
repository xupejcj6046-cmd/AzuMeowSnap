// AzuMeowSnap 選範圍畫面單鍵（12/25，接手 ShareX 第 ③ 段）：F 整個螢幕直接完成、
// E 完成並開啟編輯器、S 捲動截圖。三個字母原本都沒被工具佔用。
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
const overlay = read("../src/windows/OverlayWindow.tsx");
const ipc = read("../src/lib/ipc.ts");
const commands = read("../src-tauri/src/commands.rs");
const zhHant = JSON.parse(read("../src/i18n/zh-Hant.json"));
const HINT = "Drag to choose a capture area   ·   Click a window   ·   F for full screen   ·   Esc to cancel";
const LANGS = ["de", "en", "es", "fr", "id", "it", "ja", "ko", "nl", "pl", "pt-BR", "ru", "th", "tr", "uk", "vi", "zh-Hans", "zh-Hant"];

test("F, E and S never collide with the drawing tools", () => {
  const tools = overlay.slice(overlay.indexOf("const map: Record<string, Tool> = {"), overlay.indexOf("if (key in map"));
  for (const key of ["f", "e", "s"]) assert.doesNotMatch(tools, new RegExp(`\\b${key}: "`));
  // Only plain letters in screenshot mode; Shift+C, Ctrl+C and so on keep their meaning.
  assert.match(overlay, /if \(!mod && !e\.altKey && !e\.shiftKey && modeRef\.current === "screenshot"\s*&& \["f", "e", "s"\]\.includes\(e\.key\.toLowerCase\(\)\)\) \{/);
});

test("F chooses the whole frozen screen and saves it like Enter", () => {
  assert.match(overlay, /if \(key === "f" && \(ph === "mode-select" \|\| ph === "selecting"\) && !hasAnnotationContentRef\.current\) \{/);
  assert.match(overlay, /chooseWholeScreenRef\.current = \(\) => \{[\s\S]*?const whole = \{ \.\.\.bounds \};[\s\S]*?afterSelection\(whole\);\s*setFinishAfterRelease\(true\);/);
  assert.match(overlay, /t\("Drag to choose a capture area   ·   Click a window   ·   F for full screen   ·   Esc to cancel"\)/);
  assert.match(zhHant["Drag to choose a capture area   ·   Click a window   ·   F for full screen   ·   Esc to cancel"], /F 截整個螢幕/);
});

test("E saves and copies like Enter, then opens the editor", () => {
  assert.match(overlay, /\} else if \(key === "e" && \(ph === "annotating" \|\| \(ph === "selecting" && chosen\)\)\) \{\s*e\.preventDefault\(\);\s*void complete\(false, false, true\);/);
  assert.match(overlay, /if \(openEditor\) await api\.confirmCapture\(result\.png, metadata, pinOnTop, upload, withCursorRef\.current, true\);/);
  assert.match(ipc, /\.\.\.\(openEditor \? \{ "x-azu-open-editor": "true" \} : \{\}\),/);
  assert.match(overlay, /<ToolButton icon="pencil\.tip" title=\{t\("Done and Open Editor"\)\} shortcut="E" disabled=\{disabled\} onClick=\{onDoneEdit\}\/>/);
  assert.match(commands, /let open_editor = match request\.headers\(\)\.get\("x-azu-open-editor"\) \{/);
  // The editor opens the saved picture once the selection screen is gone.
  assert.match(commands, /if completed\.open_editor && !completed\.pin_on_top \{/);
});

test("the F hint says what F does in every language, and E's button reads naturally", () => {
  // 12/25 說人話檢查：「F 整個螢幕」只有名詞，跟「Esc 取消」不對稱，要帶動作。
  for (const lang of LANGS) {
    const text = JSON.parse(read(`../src/i18n/${lang}.json`))[HINT];
    assert.ok(text?.includes("F"), lang);
  }
  assert.match(zhHant[HINT], /F 截整個螢幕/);
  // 多螢幕時 F 截的是凍結的那一個：按下截圖鍵時滑鼠所在的螢幕（capture_active_display_inner）。
  assert.match(read("../README.md"), /F 直接截整個螢幕（有多個螢幕時，是出現選範圍畫面的那一個，也就是按下截圖鍵時滑鼠所在的螢幕）/);
  assert.match(read("../src-tauri/src/capture/windows.rs"), /let \(cursor_x, cursor_y\) = cursor_position\(\)\?;[\s\S]{0,900}\.or_else\(\|\| monitors\.first\(\)\)/);
  assert.match(JSON.parse(read("../src/i18n/zh-Hans.json"))[HINT], /F 截取整个屏幕/);
  assert.equal(zhHant["Done and Open Editor"], "完成並開啟編輯器");
  assert.equal(JSON.parse(read("../src/i18n/zh-Hans.json"))["Done and Open Editor"], "完成并打开编辑器");
});

test("the shortcut list in Settings names F, E, S and C", () => {
  const settings = read("../src/settings/ShortcutsSettings.tsx");
  assert.match(settings, /\["Capture the whole screen", \["F"\]\], \["Done and Open Editor", \["E"\]\], \["Scrolling Screenshot", \["S"\]\],\s*\["Include the mouse cursor in screenshots", \["C"\]\],/);
  assert.equal(zhHant["Capture the whole screen"], "截整個螢幕");
});

test("S starts a scrolling capture of the chosen area, like the toolbar button", () => {
  assert.match(overlay, /\} else if \(key === "s" && ph === "selecting" && chosen\) \{\s*e\.preventDefault\(\);\s*void startScrollCaptureRef\.current\(\);/);
  assert.match(overlay, /startScrollCaptureRef\.current = startScrollCapture;/);
  assert.match(overlay, /icon="arrows\.up\.down"[\s\S]{0,260}shortcut="S"/);
});
