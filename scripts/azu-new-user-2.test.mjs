// AzuMeowSnap: second batch of fixes from the new-user test of 12/25 (settings
// a new user could not place, words they did not understand, missing feedback).
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { createLibraryHarness, nodes, settleRequests } from "./helpers/library-render-harness.mjs";

const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
const zhHant = JSON.parse(read("../src/i18n/zh-Hant.json"));
const zhHans = JSON.parse(read("../src/i18n/zh-Hans.json"));
const translated = (key) => {
  assert.ok(zhHant[key] && zhHant[key] !== key, `zh-Hant: ${key}`);
  assert.ok(zhHans[key] && zhHans[key] !== key, `zh-Hans: ${key}`);
};
const texts = (tree) => nodes(tree).filter((node) => typeof node === "string" || typeof node === "number").join("");
const button = (tree, label) => nodes(tree).find((node) => node?.type === "button" && texts(node.props.children) === label);
const mount = (file, name, api) => {
  const source = 'import React from "react";\n' + read(`../src/settings/${file}.tsx`);
  const component = createLibraryHarness(api, source).mount(name, {});
  component.render();
  return component;
};

// #5 ---------------------------------------------------------------------------

test("start at login + Print Screen lives under General → Advanced, not on the Upload tab", () => {
  const settings = read("../src/settings/SettingsView.tsx");
  const general = settings.slice(settings.indexOf("function GeneralSettingsSection"), settings.indexOf("function DeleteProfileDialog"));
  const advanced = general.match(/<details className="azu-advanced">([\s\S]*?)<\/details>/)?.[1] ?? "";
  assert.match(advanced, /<summary>\{t\("Advanced"\)\}<\/summary>/);
  assert.match(advanced, /<AzuPrintScreenSetup \/>\s*<AzuSettingsTransfer \/>/, "both system-changing parts are folded away");
  assert.equal((settings.match(/<AzuSettingsTransfer \/>/g) ?? []).length, 1);
  const upload = read("../src/settings/AzuUploadSettings.tsx");
  for (const gone of ["azuRegister", "azuResetRegistration", "Set Up Now", "One-click setup"]) {
    assert.ok(!upload.includes(gone), `the Upload tab no longer has ${gone}`);
  }
  assert.equal(zhHant.Advanced, "進階");
  assert.equal(zhHant["Start at login and use the Print Screen key"], "開機啟動並使用 Print Screen 鍵");
  for (const key of ["Advanced", "Start at login and use the Print Screen key", "Turn On Both",
    "These change Windows settings or replace your current settings. Most people never need them."]) translated(key);
  assert.ok(!Object.values(zhHant).some((value) => value.includes("一鍵登記")), "the old name is gone everywhere");
});

test("the moved setup still runs the same two commands, once per press, and shows the result", async () => {
  const calls = [];
  const status = { startupEnabled: false, printScreenCaptures: false, snippingValue: 1, backupSaved: false, message: null };
  const component = mount("AzuPrintScreenSetup", "AzuPrintScreenSetup", {
    azuRegistrationStatus: async () => status,
    azuRegister: async () => { calls.push("register"); return { ...status, startupEnabled: true, printScreenCaptures: true, message: "已開啟" }; },
    azuResetRegistration: async () => { calls.push("reset"); return { ...status, message: "已改回" }; },
  });
  await settleRequests();
  const on = button(component.render(), "Turn On Both");
  assert.ok(on, "the button says what it does");
  assert.equal(on.props.className, "kiri-button kiri-button--secondary", "not the most eye-catching button any more");
  on.props.onClick(); on.props.onClick();
  await settleRequests();
  assert.deepEqual(calls, ["register"]);
  assert.ok(nodes(component.render()).includes("已開啟"), "success is shown");
  button(component.render(), "Restore Previous Setup").props.onClick();
  await settleRequests();
  assert.deepEqual(calls, ["register", "reset"]);
  const tip = read("../src/settings/AzuPrintScreenSetup.tsx").match(/<AzuInfoTip text="([^"]+)"/)?.[1];
  translated(tip);
  component.unmount();
});

test("until Print Screen is AzuMeowSnap's, the card says which button to press and that it also starts at login", async () => {
  const hint = "To make the Print Screen key open AzuMeowSnap, press Turn On Both. That button also makes AzuMeowSnap start with Windows.";
  translated(hint);
  assert.equal(zhHant[hint], "要讓 Print Screen 鍵叫出阿梓喵截，請按「兩個都開啟」。這顆按鈕會同時設定開機自動啟動。");
  const status = { startupEnabled: false, printScreenCaptures: false, snippingValue: 1, backupSaved: false, message: null };
  const component = mount("AzuPrintScreenSetup", "AzuPrintScreenSetup", {
    azuRegistrationStatus: async () => status,
    azuRegister: async () => ({ ...status, startupEnabled: true, printScreenCaptures: true, message: "已開啟" }),
    azuResetRegistration: async () => status,
  });
  assert.ok(!nodes(component.render()).includes(hint), "nothing is said before the state is known");
  await settleRequests();
  assert.ok(nodes(component.render()).includes(hint), "shown while Print Screen is not AzuMeowSnap's");
  assert.ok(nodes(component.render()).includes("Reset puts everything back the way it was before setup."));
  button(component.render(), "Turn On Both").props.onClick();
  await settleRequests();
  assert.ok(!nodes(component.render()).includes(hint), "gone once it is on");
  component.unmount();
});

test("the registry logic is untouched: only the words of its messages changed", () => {
  const rust = read("../src-tauri/src/azu_registration.rs");
  assert.ok(!rust.includes("一鍵登記"));
  // Error messages use the button's words too ("開啟", not the old "登記").
  const messages = [...rust.matchAll(/"([^"]*[\u4e00-\u9fff][^"]*)"/g)].map((match) => match[1]);
  assert.deepEqual(messages.filter((text) => text.includes("登記")), []);
  assert.ok(messages.includes("開機啟動沒有開啟成功。"));
  assert.match(rust, /再按一次「兩個都開啟」/);
  assert.match(rust, /snipping::write\(Some\(0\)\)\?;/);
  assert.match(rust, /shortcut_settings::replace\(app, ShortcutAction::Capture, Some\(PRINT_SCREEN\)\)/);
  assert.match(rust, /crate::startup_settings::azu_set_startup\(true\)/);
});

test("the first guide step points to the new place", () => {
  const guide = read("../src/settings/AzuGuide.tsx");
  const first = guide.match(/GUIDE_STEPS = \[\s*"([^"]+)"/)?.[1] ?? "";
  assert.match(first, /Settings → General → Advanced and press Turn On Both\. That button also makes AzuMeowSnap start with Windows\.$/);
  // Real-machine test 12/25: it names the button and says it also turns on start at login.
  assert.ok(zhHant[first].endsWith("到「設定」→「一般」→「進階」按「兩個都開啟」，這顆按鈕會同時設定開機自動啟動。"));
  assert.ok(zhHans[first].includes("“两个都开启”") && zhHans[first].includes("开机自动启动"));
  assert.ok(!guide.includes("Set Up Now"));
});

// #6 ---------------------------------------------------------------------------

test("the Upload tab says it can be skipped and opens azu-cat's My Files page", async () => {
  let opened = 0;
  const component = mount("AzuUploadSettings", "AzuUploadSettings", {
    azuGetUploadSettings: async () => ({ configured: false, keyPrefix: null, hold: "keep", copy: "url", holds: ["keep"] }),
    azuOpenUploadKeyPage: async () => { opened++; },
  });
  await settleRequests();
  const tree = component.render();
  for (const line of ["Only needed to share captures as a web link",
    "If you just copy and paste captures, you can skip this page.",
    "azu-cat is the image host for the Azu apps. Sign in there, open My Files, make an upload key (it starts with azk_) and paste it below."]) {
    assert.ok(nodes(tree).includes(line), line);
    translated(line);
  }
  button(tree, "Open azu-cat My Files").props.onClick();
  await settleRequests();
  assert.equal(opened, 1);
  for (const key of ["Open azu-cat My Files", "Couldn't open the azu-cat page. Open azu-cat.com/me in your browser."]) translated(key);
  assert.notEqual(zhHant["Direct image link"], "圖片直連網址", "plain words for the link kinds");
  component.unmount();
});

test("the page is a fixed azu-cat address, opened only from the settings window", () => {
  const rust = read("../src-tauri/src/azu_upload.rs");
  assert.match(rust, /pub const KEY_PAGE: &str = "https:\/\/azu-cat\.com\/me";/);
  const command = rust.match(/pub fn azu_open_upload_key_page\([\s\S]*?\n\}/)?.[0] ?? "";
  assert.match(command, /\(window: WebviewWindow\)/, "no address comes from the window");
  assert.match(command, /settings_window\(&window\)\?;/);
  assert.match(command, /open_external_url\(KEY_PAGE\)/);
  assert.match(read("../src-tauri/src/lib.rs"), /generate_handler!\[[\s\S]*?\bazu_upload::azu_open_upload_key_page,/);
  assert.match(read("../src/lib/ipc.ts"), /azuOpenUploadKeyPage: \(\) => invoke<void>\("azu_open_upload_key_page"\)/);
});

test("guide step 3 says sharing a link is optional", () => {
  const guide = read("../src/settings/AzuGuide.tsx");
  const third = [...guide.matchAll(/^  "([^"]+)",$/gm)].map((match) => match[1])[2] ?? "";
  assert.match(third, /^Optional:/);
  assert.ok(zhHant[third].startsWith("選用："));
  assert.ok(zhHant[third].includes("可以跳過"));
});

// #10 --------------------------------------------------------------------------

test("Relaunch as Administrator is folded under the shortcut list, not next to the title", () => {
  const shortcuts = read("../src/settings/ShortcutsSettings.tsx");
  const title = shortcuts.match(/<div className="kiri-shortcuts-title">[\s\S]*?<\/div>/)?.[0] ?? "";
  assert.ok(!title.includes("AdministratorShortcutsAction"));
  assert.ok(shortcuts.indexOf("<AdministratorShortcutsAction />") > shortcuts.indexOf("kiri-shortcut-action-groups"));
  for (const key of ["A shortcut doesn't work in some windows?",
    "Windows blocks shortcuts while a window opened as administrator (such as Task Manager) is in front. Relaunching as administrator lets them work there too. If you decline the Windows prompt, Kiri restarts normally."]) translated(key);
});

// #7 ---------------------------------------------------------------------------

test("the capture and the image editor size new text to the capture; video keeps its own scaling", () => {
  const props = (file) => read(`../src/windows/${file}.tsx`).match(/<AnnotationCanvas\s[\s\S]*?\/>/)?.[0] ?? "";
  assert.match(props("OverlayWindow"), /\sautoTextSize\s/);
  assert.match(props("EditorWindow"), /\sautoTextSize\s/);
  assert.ok(!props("VideoAnnotationsEditor").includes("autoTextSize"), "video already scales sizes to the video");
});

// #8 ---------------------------------------------------------------------------

test("the capture check mark also says Copy", () => {
  const overlay = read("../src/windows/OverlayWindow.tsx");
  assert.match(overlay, /<ToolButton icon="checkmark" title=\{t\("Done — Copy to clipboard"\)\} label=\{t\("Copy"\)\} shortcut="Enter" primary/);
  assert.equal(zhHant.Copy, "複製");
  const button = read("../src/components/AnnotationToolbarButton.tsx");
  assert.match(button, /\{props\.label && <span className="kiri-annotation-toolbar-label">\{props\.label\}<\/span>\}/);
  const css = read("../src/components/annotation-toolbar.css");
  assert.match(css, /\[data-primary\]\[data-label\] \{width:auto; flex-basis:auto;/, "the button grows to fit the word");
});

// #12～#14 --------------------------------------------------------------------

test("Taiwanese wording: click a window, control points, rename, 標註", () => {
  assert.ok(zhHant["Drag to choose a capture area   ·   Click a window   ·   F for full screen   ·   Esc to cancel"].includes("點一下選整個視窗"));
  assert.ok(zhHant["Drag to choose a recording area   ·   Click a window   ·   Esc to cancel"].includes("點一下選整個視窗"));
  assert.equal(zhHant.Rename, "重新命名");
  for (const [key, value] of Object.entries(zhHant)) {
    for (const word of ["窗體", "手柄", "重命名", "標注", "單擊"]) assert.ok(!value.includes(word), `${key}: ${word}`);
  }
  assert.equal(zhHant["Clear Annotations"], "清除標註");
  assert.equal(zhHant["Numbered callout"], "序號標註");
});

// #15 --------------------------------------------------------------------------

test("closing the Library says once per run that the program keeps running", () => {
  const lib = read("../src-tauri/src/lib.rs");
  const close = lib.match(/if let tauri::WindowEvent::CloseRequested \{ api, \.\. \} = event \{[\s\S]*?\n {16}\}/)?.[0] ?? "";
  assert.match(close, /api\.prevent_close\(\);\s*let _ = window\.hide\(\);/, "closing still only hides it");
  assert.match(close, /!state::toast_is_visible\(window\.app_handle\(\)\)/, "never over a completion card");
  assert.match(close, /LIBRARY_HIDDEN_HINT_SHOWN\.swap\(true/, "once per run");
  assert.match(close, /state::emit_hint\(/);
  const hint = lib.match(/const LIBRARY_HIDDEN_HINT: &str =\s*"([^"]+)";/)?.[1];
  assert.ok(hint);
  translated(hint);
  assert.ok(zhHant[hint].includes("工作列"));
});

// Shared list: technical words in plain language --------------------------------

test("the report link says it opens a web page, and old variant characters are gone", () => {
  const key = "Opens a new GitHub issue with the program, version and last error filled in. To attach the full log, read it first and paste it yourself.";
  assert.ok(zhHant[key].startsWith("在瀏覽器開啟回報問題的網頁"));
  assert.ok(!zhHant[key].includes("新問題頁"));
  assert.ok(!Object.values(zhHant).some((value) => value.includes("啓")));
});
