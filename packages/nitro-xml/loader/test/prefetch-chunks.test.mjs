// The open prefetches (#1399) name chunks as plain strings, and a failed prefetch is only reported where the chunk is
// used, so a typo would quietly bring the one-after-another round trips back. Check that each named chunk exists.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, existsSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";

const lazy = join(dirname(fileURLToPath(import.meta.url)), "..", "lazy");

function named(file, from, to) {
  const src = readFileSync(join(lazy, file), "utf8");
  const start = src.indexOf(from);
  assert.ok(start >= 0, `${from} in ${file}`);
  const body = src.slice(start, src.indexOf(to, start));
  return [...body.matchAll(/import\("\.\/([\w-]+\.js)"\)/g)].map((m) => m[1]);
}

test("the page prefetch names chunks that exist, for every format", () => {
  const chunks = named("load-url.js", "function warmChunks", "\n}\n");
  for (const c of ["pptx-slideshow.js", "pptx-caret.js", "docx-pages.js", "docx-caret.js", "xlsx-grid-style.js"]) {
    assert.ok(chunks.includes(c), `warmChunks prefetches ${c}`);
  }
  for (const c of chunks) assert.ok(existsSync(join(lazy, c)), `${c} exists`);
});

test("the worker prefetch names chunks that exist and covers the first frame", () => {
  const chunks = named("wasm-cache.js", "WorkerGlobalScope", "\n}\n");
  for (const c of ["load-fonts.js", "frame-build.js", "edit-warm.js"]) assert.ok(chunks.includes(c), `worker prefetches ${c}`);
  for (const c of chunks) assert.ok(existsSync(join(lazy, c)), `${c} exists`);
});
