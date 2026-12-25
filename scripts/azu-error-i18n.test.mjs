// AzuMeowSnap: error messages from the Rust side reach the library banner, the
// completion card, GIF failures and QR feedback as raw text. 12/25 a real
// capture showed "Screen capture could not start: Windows screen capture did
// not return a frame within 8 seconds…" in English inside the Chinese UI,
// because the old lookup only matched whole sentences.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";
import test from "node:test";
import ts from "typescript";

const languages = ["en", "zh-Hans", "zh-Hant", "ja", "de", "ko", "fr", "ru",
  "es", "pt-BR", "it", "th", "vi", "id", "tr", "pl", "nl", "uk"];
const dictionaries = Object.fromEntries(languages.map(language => [language,
  JSON.parse(readFileSync(new URL(`../src/i18n/${language}.json`, import.meta.url))),
]));
const read = path => readFileSync(new URL(path, import.meta.url), "utf8");

function i18nModule() {
  const exports = {};
  const code = ts.transpileModule(read("../src/i18n/index.ts"), { compilerOptions: {
    module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022,
  } }).outputText;
  vm.runInNewContext(code, { exports, document: { documentElement: { lang: "" } }, navigator: { language: "en" },
    require: path => ({ __esModule: true, default: dictionaries[path.slice(2, -5)] }),
  });
  return exports;
}

const SEEN_ON_12_25 = "Screen capture could not start: Windows screen capture did not return a frame within 8 seconds. Restart Kiri if capture remains unavailable.";

// Sentences that can reach the screen as raw text, and the Rust file that writes each one.
const PRODUCERS = {
  "Screen capture could not start: %@": ["commands.rs", "Screen capture could not start: {error}"],
  "A previous Windows screen capture is still waiting for the operating system. Restart Kiri if capture remains unavailable.": ["capture/windows.rs"],
  "Could not start the Windows capture worker: %@": ["capture/windows.rs", "Could not start the Windows capture worker: {error}"],
  "Windows screen capture did not return a frame within %d seconds. Restart Kiri if capture remains unavailable.": ["capture/windows.rs", "Windows screen capture did not return a frame within {} seconds. Restart Kiri if capture remains unavailable."],
  "The Windows screen capture worker stopped unexpectedly.": ["capture/windows.rs"],
  "The Windows screen capture worker reported its first frame more than once.": ["capture/windows.rs"],
  "Invalid display width.": ["capture/windows.rs"],
  "Invalid display height.": ["capture/windows.rs"],
  "GetCursorPos failed: %@": ["capture/windows.rs", "GetCursorPos failed: {e}"],
  "Kiri's window could not be hidden before capture.": ["platform/windows.rs"],
  "The display index is too large.": ["capture/windows.rs"],
  "Could not save GIF: %@": ["commands.rs", "Could not save GIF: {error}"],
  "Library changed during GIF conversion.": ["commands.rs"],
  "Only recordings with a known duration can be converted to GIF.": ["commands.rs"],
  "The screenshot changed after the editor opened.": ["qr_commands.rs"],
};

test("the 12/25 capture error reads as one Chinese sentence", async () => {
  const i18n = i18nModule();
  await i18n.loadLanguage("zh-Hant");
  assert.equal(i18n.translateMessage(SEEN_ON_12_25),
    "無法開始截圖：Windows 在 8 秒內沒有傳回畫面。如果一直不能截圖，請重新開啟阿梓喵截。");
  await i18n.loadLanguage("zh-Hans");
  assert.equal(i18n.translateMessage(SEEN_ON_12_25),
    "无法开始截图：Windows 在 8 秒内没有返回画面。如果一直无法截图，请重启阿梓喵截。");
  await i18n.loadLanguage("en");
  assert.equal(i18n.translateMessage(SEEN_ON_12_25),
    "Screen capture could not start: Windows screen capture did not return a frame within 8 seconds. Restart AzuMeowSnap if capture remains unavailable.");
});

test("every language translates both halves and keeps the number of seconds", async () => {
  const i18n = i18nModule();
  for (const language of languages.filter(language => language !== "en")) {
    await i18n.loadLanguage(language);
    for (const seconds of [8, 30]) {
      const text = i18n.translateMessage(SEEN_ON_12_25.replace("8 seconds", `${seconds} seconds`));
      assert.doesNotMatch(text, /could not start|did not return a frame|Restart Kiri/, `${language}: ${text}`);
      assert.match(text, new RegExp(`(^|\\D)${seconds}(\\D|$)`), `${language}: ${text}`);
    }
  }
});

test("a detail with no translation stays as Windows wrote it, after a translated prefix", async () => {
  const i18n = i18nModule();
  await i18n.loadLanguage("zh-Hant");
  assert.equal(i18n.translateMessage("Screen capture could not start: Access is denied. (0x80070005)"),
    "無法開始截圖：Access is denied. (0x80070005)");
  assert.equal(i18n.translateMessage("Could not save GIF: Library changed during GIF conversion."),
    "無法儲存 GIF：轉成 GIF 時素材庫有變動。");
  // whole sentences still win, and unknown text is left alone
  assert.equal(i18n.translateMessage("Could not create GIF"), dictionaries["zh-Hant"]["Could not create GIF"]);
  assert.equal(i18n.translateMessage("Something no dictionary has: 42"), "Something no dictionary has: 42");
  assert.equal(i18n.translateMessage(""), "");
});

test("each translated sentence is still written by the Rust side word for word", () => {
  for (const [key, [file, literal]] of Object.entries(PRODUCERS)) {
    const source = read(`../src-tauri/src/${file}`);
    assert.ok(source.includes(literal ?? key), `${file} no longer writes: ${literal ?? key}`);
    for (const language of languages) assert.ok(dictionaries[language][key], `${language}: ${key}`);
  }
  assert.equal(read("../src-tauri/src/commands.rs").split("Screen capture could not start: {error}").length - 1, 2);
  // the composed sentence shapes translateMessage() may split are exactly the templated keys above
  const index = read("../src/i18n/index.ts");
  const listed = [...index.slice(index.indexOf("BACKEND_MESSAGE_TEMPLATES"), index.indexOf("]);", index.indexOf("BACKEND_MESSAGE_TEMPLATES")))
    .matchAll(/^\s*"([^"]+)",/gm)].map(match => match[1]);
  assert.deepEqual(listed.sort(), Object.keys(PRODUCERS).filter(key => /%[@d]/.test(key)).sort());
});

test("only the listed sentence shapes are split; other keys ending in a placeholder are not", async () => {
  const i18n = i18nModule();
  await i18n.loadLanguage("zh-Hant");
  // "Error code: %@" is a real key, but the backend never composes it, so it is not split
  assert.equal(i18n.translateMessage("Error code: 42"), "Error code: 42");
});

test("every place that shows raw error text goes through translateMessage", () => {
  const library = read("../src/windows/LibraryWindow.tsx");
  assert.match(library, /\{translateMessage\(error\.message\)\}/);
  assert.match(library, /<p>\{translateMessage\(job\.error \?\? ""\)\}<\/p>/);
  assert.doesNotMatch(library, /\{t\(error\.message\)\}|<p>\{job\.error\}<\/p>/);
  const toast = read("../src/windows/ToastWindow.tsx");
  assert.match(toast, /\? translateMessage\(actionError\)/);
  assert.match(toast, /: translateMessage\(visibleCompletion\.detail\);/);
  assert.match(read("../src/qr/QrResults.tsx"), /setMessage\(translateMessage\(typeof error === "string"/);
});

test("the first capture after launch waits longer and a late frame is still used", () => {
  const windows = read("../src-tauri/src/capture/windows.rs");
  assert.match(windows, /const FROZEN_FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs\(30\);/);
  assert.match(windows, /const FROZEN_LATE_FRAME_GRACE: Duration = Duration::from_secs\(2\);/);
  assert.match(windows, /frozen_native_frame_timeout\(FROZEN_CAPTURE_HAS_FRAME\.load\(Ordering::Acquire\)\)/);
  assert.match(windows, /Err\(mpsc::RecvTimeoutError::Timeout\) => \{\s*let late = receiver\.recv_timeout\(late_frame_grace\);/);
});
