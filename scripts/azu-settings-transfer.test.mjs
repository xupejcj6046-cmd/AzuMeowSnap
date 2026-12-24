// AzuMeowSnap: settings export / import panel in Settings → General.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { createLibraryHarness, nodes, settleRequests } from "./helpers/library-render-harness.mjs";

const source = 'import React from "react";\n'
  + readFileSync(new URL("../src/settings/AzuSettingsTransfer.tsx", import.meta.url), "utf8");
const rust = readFileSync(new URL("../src-tauri/src/azu_settings_transfer.rs", import.meta.url), "utf8");
const settingsView = readFileSync(new URL("../src/settings/SettingsView.tsx", import.meta.url), "utf8");

const texts = (tree) => nodes(tree).filter(node => typeof node === "string" || typeof node === "number").join("");
const button = (tree, label) => nodes(tree).find(node => node?.type === "button" && texts(node.props.children) === label);

function mount(api) {
  const harness = createLibraryHarness(api, source);
  const component = harness.mount("AzuSettingsTransfer", {});
  component.render();
  return component;
}

test("the panel sits in the General tab and never shows or sends the upload key", () => {
  const general = settingsView.slice(settingsView.indexOf("function GeneralSettingsSection"));
  assert.match(general.slice(0, general.indexOf("function DeleteProfileDialog")), /<AzuSettingsTransfer \/>/);
  // The exporter builds its file only from Snapshot, which has no key field,
  // and never touches Credential Manager.
  const snapshot = rust.slice(rust.indexOf("pub struct Snapshot"), rust.indexOf("impl Default for Snapshot"));
  assert.doesNotMatch(snapshot, /key_prefix|upload_key|password|token/i);
  assert.doesNotMatch(rust, /keyring|read_key|get_password/);
});

test("export reports where the key went and restore appears only after an import backup", async () => {
  const calls = [];
  let backupSavedAt = null;
  const reply = (message) => async () => ({ backupSavedAt, message });
  const component = mount({
    azuSettingsTransferStatus: async () => { calls.push("status"); return { backupSavedAt, message: null }; },
    azuExportSettings: async () => { calls.push("export"); return reply("已匯出設定。上傳金鑰不會放進設定檔")(); },
    azuImportSettings: async () => { calls.push("import"); backupSavedAt = "2026-12-24T15:04:05+08:00"; return reply("已匯入設定，請到「上傳」分頁確認金鑰")(); },
    azuRestoreSettingsBackup: async () => { calls.push("restore"); return reply("已還原成匯入前的設定。")(); },
  });
  await settleRequests();
  let tree = component.render();
  assert.equal(button(tree, "Restore Settings Before Import"), undefined, "no backup, no restore button");

  button(tree, "Export Settings…").props.onClick();
  await settleRequests();
  tree = component.render();
  assert.match(texts(tree), /上傳金鑰不會放進設定檔/);

  button(tree, "Import Settings…").props.onClick();
  await settleRequests();
  tree = component.render();
  assert.match(texts(tree), /請到「上傳」分頁確認金鑰/);
  assert.match(texts(tree), /2026-12-24 15:04:05/);
  button(tree, "Restore Settings Before Import").props.onClick();
  await settleRequests();
  assert.match(texts(component.render()), /已還原成匯入前的設定/);
  assert.deepEqual(calls, ["status", "export", "import", "restore"]);
  component.unmount();
});

test("a refused import shows the Chinese reason and keeps the panel usable", async () => {
  const component = mount({
    azuSettingsTransferStatus: async () => ({ backupSavedAt: null, message: null }),
    azuImportSettings: async () => { throw "這不是阿梓喵截的設定檔（可能是別的程式的檔案），沒有匯入。"; },
  });
  await settleRequests();
  button(component.render(), "Import Settings…").props.onClick();
  await settleRequests();
  const tree = component.render();
  const alert = nodes(tree).find(node => node?.props?.role === "alert");
  assert.match(texts(alert), /不是阿梓喵截的設定檔/);
  assert.equal(button(tree, "Import Settings…").props.disabled, false);
  component.unmount();
});

test("the last action's message goes away when the next one fails", async () => {
  const component = mount({
    azuSettingsTransferStatus: async () => ({ backupSavedAt: null, message: null }),
    azuExportSettings: async () => ({ backupSavedAt: null, message: "已匯出設定。" }),
    azuImportSettings: async () => { throw "設定檔壞掉了（不是正確的 JSON），沒有匯入。"; },
  });
  await settleRequests();
  button(component.render(), "Export Settings…").props.onClick();
  await settleRequests();
  assert.match(texts(component.render()), /已匯出設定/);
  button(component.render(), "Import Settings…").props.onClick();
  await settleRequests();
  const tree = component.render();
  assert.doesNotMatch(texts(tree), /已匯出設定/);
  assert.match(texts(tree), /設定檔壞掉了/);
  component.unmount();
});

test("double clicks run one import at a time", async () => {
  let imports = 0;
  let finish;
  const component = mount({
    azuSettingsTransferStatus: async () => ({ backupSavedAt: null, message: null }),
    azuImportSettings: () => { imports++; return new Promise(resolve => { finish = resolve; }); },
  });
  await settleRequests();
  const first = button(component.render(), "Import Settings…");
  first.props.onClick();
  first.props.onClick();
  await settleRequests();
  assert.equal(imports, 1);
  assert.equal(button(component.render(), "Import Settings…").props.disabled, true);
  finish({ backupSavedAt: null, message: null });
  await settleRequests();
  assert.equal(button(component.render(), "Import Settings…").props.disabled, false);
  component.unmount();
});
