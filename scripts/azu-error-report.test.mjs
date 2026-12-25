// AzuMeowSnap: error reports section in Settings → General (series rule 5).
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { createLibraryHarness, nodes, settleRequests } from "./helpers/library-render-harness.mjs";

const source = 'import React from "react";\n'
  + readFileSync(new URL("../src/settings/AzuErrorReport.tsx", import.meta.url), "utf8");
const glue = readFileSync(new URL("../src-tauri/src/azu_report_glue.rs", import.meta.url), "utf8");
const transfer = readFileSync(new URL("../src-tauri/src/azu_settings_transfer.rs", import.meta.url), "utf8");
const settingsView = readFileSync(new URL("../src/settings/SettingsView.tsx", import.meta.url), "utf8");
const main = readFileSync(new URL("../src/main.tsx", import.meta.url), "utf8");
const zhHant = JSON.parse(readFileSync(new URL("../src/i18n/zh-Hant.json", import.meta.url), "utf8"));

const PRIVACY = "只傳程式版本、錯誤發生在程式的哪一行、Windows 版本和硬體型號，不傳檔名、路徑或任何你輸入的內容；伺服器不存 IP。";
const texts = (tree) => nodes(tree).filter(node => typeof node === "string" || typeof node === "number").join("");
const button = (tree, label) => nodes(tree).find(node => node?.type === "button" && texts(node.props.children) === label);
const select = (tree) => nodes(tree).find(node => node?.type === "select");

function mount(api) {
  const harness = createLibraryHarness(api, source);
  const component = harness.mount("AzuErrorReport", {});
  component.render();
  return component;
}

test("the section sits in the General tab after the guide row, outside Advanced", () => {
  const general = settingsView.slice(settingsView.indexOf("function GeneralSettingsSection"));
  const body = general.slice(0, general.indexOf("function DeleteProfileDialog"));
  assert.match(body, /<AzuGuideSettingRow \/>\s*<AzuErrorReport \/>/);
  assert.ok(body.indexOf("<AzuErrorReport />") < body.indexOf('<details className="azu-advanced">'));
});

test("the default is ask, the three choices are offered and the privacy sentence is shown", async () => {
  const component = mount({ azuReportStatus: async () => ({ mode: "ask", privacy: PRIVACY }) });
  await settleRequests();
  const tree = component.render();
  const s = select(tree);
  assert.equal(s.props.value, "ask");
  const options = nodes(s.props.children).filter(n => n?.type === "option").map(n => n.props.value);
  assert.deepEqual(options, ["ask", "auto", "never"]);
  assert.match(texts(tree), /伺服器不存 IP/);
  component.unmount();
});

test("changing the choice saves it and shows the saved value", async () => {
  const calls = [];
  const component = mount({
    azuReportStatus: async () => ({ mode: "ask", privacy: PRIVACY }),
    azuReportSetMode: async (mode) => { calls.push(mode); return { mode, privacy: PRIVACY }; },
  });
  await settleRequests();
  select(component.render()).props.onChange({ target: { value: "never" } });
  await settleRequests();
  assert.deepEqual(calls, ["never"]);
  assert.equal(select(component.render()).props.value, "never");
  component.unmount();
});

test("open log folder and report a problem call the backend; a failure shows the reason", async () => {
  const calls = [];
  const component = mount({
    azuReportStatus: async () => ({ mode: "auto", privacy: PRIVACY }),
    azuReportOpenLogs: async () => { calls.push("logs"); },
    azuReportOpenIssue: async () => { calls.push("issue"); throw "打不開回報問題頁"; },
  });
  await settleRequests();
  button(component.render(), "Open log folder").props.onClick();
  await settleRequests();
  button(component.render(), "Report a problem").props.onClick();
  await settleRequests();
  const tree = component.render();
  assert.deepEqual(calls, ["logs", "issue"]);
  assert.match(texts(nodes(tree).find(n => n?.props?.role === "alert")), /打不開回報問題頁/);
  assert.equal(select(tree).props.value, "auto", "a failed button keeps the saved choice");
  component.unmount();
});

test("the consent choice never goes into the exported settings file", () => {
  const snapshot = transfer.slice(transfer.indexOf("pub struct Snapshot"), transfer.indexOf("impl Default for Snapshot"));
  assert.doesNotMatch(snapshot, /report|consent|azu_report/i);
  assert.doesNotMatch(transfer, /azu_report/);
});

test("frontend errors send only text to the local log command, never to the network", () => {
  assert.match(main, /addEventListener\("error"/);
  assert.match(main, /addEventListener\("unhandledrejection"/);
  assert.match(main, /invoke\("azu_report_frontend_error"/);
  assert.doesNotMatch(main, /fetch\(/);
  // The Rust side logs the text and records only code E1005 with no location.
  const fe = glue.slice(glue.indexOf("pub fn azu_report_frontend_error"));
  assert.match(fe, /log::error!/);
  assert.match(fe, /error_at\(CODE_FRONTEND, ""\)/);
  // A harmless WebView2 notice is not an error; the log stops growing after a limit.
  const report = main.slice(main.indexOf("function reportFrontendError"));
  assert.ok(report.indexOf("/^ResizeObserver loop/.test(message)) return;") < report.indexOf("invoke("));
  assert.match(fe, /match frontend_log\(seen\)/);
});

test("every new string has a Traditional Chinese translation", () => {
  for (const key of ["Error reports", "When something goes wrong", "Ask me every time", "Send automatically",
    "Don't send", "Open log folder", "Report a problem"]) {
    assert.ok(zhHant[key] && zhHant[key] !== key, key);
  }
  assert.equal(zhHant["Ask me every time"], "每次問我");
});

test("the stored choice is read again when the window comes back", () => {
  // The next-start question may store "send automatically" after Settings was opened.
  const raw = readFileSync(new URL("../src/settings/AzuErrorReport.tsx", import.meta.url), "utf8");
  assert.match(raw, /window\.addEventListener\("focus", load\)/);
  assert.match(raw, /window\.removeEventListener\("focus", load\)/);
  assert.match(raw, /document\.addEventListener\("visibilitychange", onVisible\)/);
  assert.match(raw, /document\.removeEventListener\("visibilitychange", onVisible\)/);
});
