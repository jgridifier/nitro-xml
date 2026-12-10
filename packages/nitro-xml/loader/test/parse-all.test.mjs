// Catches: a merge leaving a loader module with a SyntaxError (e.g. `const tables` declared twice in the ribbon), which only fails in the browser when the lazy chunk loads
// SPDX-License-Identifier: MIT
import { test } from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { join } from "node:path";

const root = new URL("..", import.meta.url).pathname;

function* walk(dir) {
  for (const ent of readdirSync(dir, { withFileTypes: true })) {
    if (ent.name === "node_modules") continue;
    const p = join(dir, ent.name);
    if (ent.isDirectory()) yield* walk(p);
    else if (ent.name.endsWith(".js")) yield p;
  }
}

test("every loader .js file parses as an ES module", () => {
  const bad = [];
  let n = 0;
  for (const file of walk(root)) {
    n++;
    const r = spawnSync(process.execPath, ["--check", "--input-type=module"], { input: readFileSync(file) });
    if (r.status !== 0) bad.push(`${file}\n${String(r.stderr).split("\n").slice(0, 6).join("\n")}`);
  }
  assert.ok(n > 0, "found no .js files");
  assert.deepEqual(bad, []);
});
