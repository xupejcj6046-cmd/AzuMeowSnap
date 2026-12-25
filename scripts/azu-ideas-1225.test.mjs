// AzuMeowSnap: bugs and quick fixes from the 12/25 idea list (A2, A5, B7).
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { createLibraryHarness, nodes, settleRequests, testAsset } from "./helpers/library-render-harness.mjs";

const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
const zhHant = JSON.parse(read("../src/i18n/zh-Hant.json"));
const zhHans = JSON.parse(read("../src/i18n/zh-Hans.json"));
const translated = (key) => {
  assert.ok(zhHant[key] && zhHant[key] !== key, `zh-Hant: ${key}`);
  assert.ok(zhHans[key] && zhHans[key] !== key, `zh-Hans: ${key}`);
};
const texts = (tree) => nodes(tree).filter((node) => typeof node === "string" || typeof node === "number").join("");
const assetCards = (tree) => nodes(tree).filter((node) => node?.type?.name === "AssetCard");
const batchBar = (tree) => nodes(tree).find((node) => node?.type?.name === "BatchActionBar");
const banner = (tree) => nodes(tree).find((node) => node?.props?.className === "library-recovery-banner");
const selectButton = (tree) => nodes(tree).find((node) => node?.type === "button" && nodes(node).includes("Select captures"));
const captures = (count, extra = () => ({})) => Array.from({ length: count }, (_, index) => ({
  ...testAsset,
  id: `00000000-0000-4000-8000-${String(index + 1).padStart(12, "0")}`,
  filename: `capture-${index + 1}.png`,
  ...extra(index),
}));

async function library(api) {
  const harness = createLibraryHarness(api);
  const component = harness.mount("LibraryWindow", {});
  component.render(); await settleRequests();
  return { harness, component };
}

function selectAll({ harness, component }) {
  selectButton(component.render()).props.onClick();
  component.render();
  harness.window.dispatchEvent({ type: "keydown", key: "a", ctrlKey: true, preventDefault() {}, target: { closest: () => null } });
  return batchBar(component.render());
}

// A2 ---------------------------------------------------------------------------

test("more than 500 selected: says the limit before the folder picker, instead of a fake partial failure", async () => {
  let exports = 0;
  const view = await library({ listAssets: async () => captures(501), exportSelectedAssets: async () => { exports++; return null; } });
  const bar = selectAll(view);
  assert.equal(bar.props.count, 501);
  bar.props.onExport();
  await settleRequests();
  assert.equal(exports, 0, "the backend refuses more than 500, so it is not asked and no folder picker opens");
  const message = texts(banner(view.component.render()));
  assert.match(message, /up to 500 captures at a time\. 501 are selected/);
  assert.doesNotMatch(message, /Some selected files/, "nothing was exported, so it must not say some failed");
  view.component.unmount();
});

test("exactly 500 still exports, and a refused export says nothing was exported", async () => {
  const calls = [];
  const view = await library({
    listAssets: async () => captures(500),
    exportSelectedAssets: async (ids) => { calls.push(ids.length); throw "Select between 1 and 500 files."; },
  });
  selectAll(view).props.onExport();
  await settleRequests();
  assert.deepEqual(calls, [500]);
  const message = texts(banner(view.component.render()));
  assert.match(message, /Couldn't export\. No files were exported\./);
  assert.doesNotMatch(message, /Some selected files/);
  view.component.unmount();
});

test("per-file failures keep the old message and file list", async () => {
  const view = await library({
    listAssets: async () => captures(2),
    exportSelectedAssets: async () => ({ exported: 1, failed: ["capture-2.png"] }),
  });
  selectAll(view).props.onExport();
  await settleRequests();
  const message = texts(banner(view.component.render()));
  assert.match(message, /Some selected files could not be exported\./);
  assert.match(message, /capture-2\.png/);
  view.component.unmount();
});

// A5 ---------------------------------------------------------------------------

test("Add/Remove Favorites still follows the selection, without a library scan per selected capture", async () => {
  const source = read("../src/windows/LibraryWindow.tsx");
  assert.doesNotMatch(source, /selectionIds\.every\(\(id\) => assets\.find/, "no selection × library comparison");
  const all = await library({ listAssets: async () => captures(3, () => ({ isFavorite: true })) });
  assert.equal(selectAll(all).props.allFavorites, true);
  all.component.unmount();
  const mixed = await library({ listAssets: async () => captures(3, (index) => ({ isFavorite: index > 0 })) });
  assert.equal(selectAll(mixed).props.allFavorites, false);
  mixed.component.unmount();
});

// B7 ---------------------------------------------------------------------------

test("the card details say which window a capture came from", async () => {
  const view = await library({ listAssets: async () => [
    { ...testAsset, sourceApplication: "葬送的芙莉蓮 第12集" },
    { ...testAsset, id: "00000000-0000-4000-8000-000000000002", sourceApplication: null },
  ] });
  const card = view.harness.mount("AssetCard", {});
  const titles = assetCards(view.component.render()).map((entry) =>
    nodes(card.render(entry.props)).find((node) => node?.type === "span" && String(node.props.title ?? "").includes("×"))?.props.title);
  assert.match(titles[0], / · Captured from: 葬送的芙莉蓮 第12集$/);
  assert.doesNotMatch(titles[1], /Captured from/);
  card.unmount(); view.component.unmount();
});

test("new words are translated", () => {
  for (const key of [
    "You can export up to 500 captures at a time. {n} are selected; export them in smaller batches.",
    "Couldn't export. No files were exported.",
    "Uploaded, BBCode Copied",
    "Uploaded, File Page Link Copied",
    "Captured from",
  ]) translated(key);
  assert.ok(zhHant["You can export up to 500 captures at a time. {n} are selected; export them in smaller batches."].includes("{n}"));
  const rust = read("../src-tauri/src/batch_export.rs");
  assert.match(rust, /ids\.len\(\) > 500/, "the front end limit matches the backend");
  assert.match(read("../src/windows/LibraryWindow.tsx"), /const MAX_EXPORT_FILES = 500;/);
});
