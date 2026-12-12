// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const repo = fileURLToPath(new URL("../../../../", import.meta.url));

function files(dir, ext, out = []) {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) {
      if (name !== "test" && name !== "node_modules") files(p, ext, out);
    } else if (name.endsWith(ext)) out.push(p);
  }
  return out;
}

/** Every `part` name the shipped tree can put on an element: HTML attributes (also inside Rust strings) and DOM sets. */
function shippedParts() {
  const src = [
    ...files(join(repo, "packages/nitro-xml/loader"), ".js"),
    ...readdirSync(join(repo, "rs/crates")).flatMap((c) => files(join(repo, "rs/crates", c, "src"), ".rs")),
  ];
  const names = new Set();
  const forms = [/\bpart=\\?["']([a-z0-9 -]+)\\?["']/g, /setAttribute\("part", "([a-z0-9 -]+)"\)/g, /\.part = "([a-z0-9 -]+)"/g];
  for (const f of src) {
    const text = readFileSync(f, "utf8");
    for (const re of forms) for (const m of text.matchAll(re)) for (const n of m[1].split(/\s+/)) if (n) names.add(n);
  }
  return names;
}

describe("documented ::part() names", () => {
  it("every part the README lists is put on an element somewhere in the shipped tree", () => {
    // Catches: a README ::part() name that no element carries (a renamed or never-added part), so a host's ::part() rule silently styles nothing.
    const readme = readFileSync(join(repo, "packages/nitro-xml/README.md"), "utf8");
    const start = readme.indexOf("`::part()` names that exist in the shipped tree:");
    assert.ok(start > 0, "README part list");
    const block = readme.slice(start, readme.indexOf("\n## ", start));
    const listed = [...block.matchAll(/^- [^:]+:([\s\S]*?)(?=^- |$(?![\s\S]))/gm)].flatMap((m) => [...m[1].matchAll(/`([a-z0-9-]+)`/g)].map((x) => x[1]));
    assert.ok(listed.length >= 20, `parsed ${listed.length} names`);
    const shipped = shippedParts();
    const missing = listed.filter((n) => !shipped.has(n));
    assert.deepEqual(missing, []);
  });
});
