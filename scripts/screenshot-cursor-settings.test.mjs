import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { createLibraryHarness, deferred, nodes, settleRequests } from "./helpers/library-render-harness.mjs";

// 截圖含游標：Settings → General
const source = `import React from "react";\n${readFileSync(new URL("../src/settings/ScreenshotCursorRow.tsx", import.meta.url), "utf8")}`;
const environment = { modules: { "./AzuGuide": { AzuInfoTip: "info-tip" } } };
const toggle = (tree) => nodes(tree).find((node) => node?.props?.role === "switch");

test("the cursor switch starts from the saved value and flips only after it is saved", async () => {
  const saved = deferred();
  const calls = [];
  const harness = createLibraryHarness({
    getScreenshotCursor: async () => false,
    setScreenshotCursor: (on) => { calls.push(on); return saved.promise; },
  }, source, environment);
  const row = harness.mount("ScreenshotCursorRow", {});
  assert.equal(toggle(row.render()).props.disabled, true, "nothing to change before the value is read");
  await settleRequests();
  let tree = row.render();
  assert.equal(toggle(tree).props["aria-checked"], false, "off by default");
  assert.ok(nodes(tree).includes("Include the mouse cursor in screenshots"));
  const tip = nodes(tree).find((node) => node?.type === "info-tip");
  assert.match(tip.props.text, /press C while choosing an area/);
  toggle(tree).props.onClick(); toggle(tree).props.onClick();
  assert.deepEqual(calls, [true], "a double click cannot write twice");
  tree = row.render();
  assert.equal(toggle(tree).props["aria-checked"], false, "the saved value stays until the write succeeds");
  saved.resolve(true); await settleRequests();
  tree = row.render();
  assert.equal(toggle(tree).props["aria-checked"], true);
  assert.equal(toggle(tree).props.disabled, false);
  row.unmount();
});

test("a failed save keeps the old value and says so", async () => {
  const harness = createLibraryHarness({
    getScreenshotCursor: async () => true,
    setScreenshotCursor: async () => { throw new Error("disk full"); },
  }, source, environment);
  const row = harness.mount("ScreenshotCursorRow", {});
  row.render(); await settleRequests();
  toggle(row.render()).props.onClick(); await settleRequests();
  const tree = row.render();
  assert.equal(toggle(tree).props["aria-checked"], true);
  assert.ok(nodes(tree).includes("Couldn't save this setting."));
  row.unmount();
});
