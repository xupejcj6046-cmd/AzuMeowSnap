#!/usr/bin/env node
// AzuMeowSnap series look: corners at most 4px. Rewrites every pixel radius
// above 4px in src/**/*.css (and the --kiri-radius-* tokens) to 4px. Circles
// written as percentages stay round. Safe to run more than once.
import { readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..", "src");
const MAX = 4;

function* cssFiles(dir) {
  for (const name of readdirSync(dir)) {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) yield* cssFiles(path);
    else if (name.endsWith(".css")) yield path;
  }
}

const clamp = (value) => value.replace(/(\d+(?:\.\d+)?)px/g, (match, number) =>
  Number(number) > MAX ? `${MAX}px` : match);

let changed = 0;
for (const file of cssFiles(root)) {
  const before = readFileSync(file, "utf8");
  const after = before
    .replace(/(border(?:-(?:top|bottom)-(?:left|right))?-radius\s*:\s*)([^;}]+)/g,
      (_match, property, value) => property + clamp(value))
    .replace(/(--kiri-radius-[a-z-]+\s*:\s*)([^;}]+)/g, (_match, property, value) => property + clamp(value));
  if (after !== before) {
    writeFileSync(file, after);
    changed += 1;
  }
}
console.log(`flattened corners in ${changed} files`);
