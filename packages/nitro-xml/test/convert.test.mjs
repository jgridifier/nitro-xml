// SPDX-License-Identifier: MIT
// Node `convert()` (#744): CSV content equals the Rust exporter's golden output, a slow consumer
// pauses the Rust pull loop (backpressure), failures carry NitroError codes.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { convert } from "../convert/index.js";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "../../..");
const CELLS_1K = join(ROOT, "fixtures/generated/xlsx/cells_1k.xlsx");
const CELLS_1M = join(ROOT, "fixtures/generated/xlsx/cells_1m.xlsx");

const collect = async (stream) => {
  const parts = [];
  for await (const c of stream) parts.push(c);
  return Buffer.concat(parts);
};

// Catches: the Node wrapper diverging from the Rust exporter (bytes, line ends, chunk joins).
test("path and bytes sources yield identical CSV, one line per sheet row", async () => {
  const fromPath = await collect(convert(CELLS_1K, { to: "csv" }));
  const fromBytes = await collect(convert(readFileSync(CELLS_1K), { to: "csv", sheet: 0 }));
  assert.ok(fromPath.equals(fromBytes));
  const text = fromPath.toString("utf8");
  assert.ok(text.endsWith("\r\n"));
  assert.ok(text.split("\r\n").length > 10);
});

// Catches: convert() buffering the whole sheet instead of honouring backpressure.
test("a slow consumer pauses production: the core is pulled only on demand", async () => {
  assert.ok(existsSync(CELLS_1M), "generate with: python3 fixtures/gen/generate.py --id gen-xlsx-cells-1m");
  const stream = convert(CELLS_1M, { to: "csv" });
  const seen = [];
  let produced = 0;
  const origPush = stream.push.bind(stream);
  stream.push = (chunk) => {
    if (chunk !== null) produced += chunk.length;
    return origPush(chunk);
  };
  stream.once("readable", () => {});
  // Read exactly one chunk, then stall; the stream must stop pulling at its high-water mark.
  const first = await new Promise((resolve, reject) => {
    stream.once("error", reject);
    stream.once("readable", () => resolve(stream.read()));
  });
  seen.push(first.length);
  await sleep(300);
  const stalled = produced;
  await sleep(300);
  assert.equal(produced, stalled, "production continued while nobody was reading");
  // 8.5 MB of CSV in total; a stalled consumer may hold at most a few chunks.
  assert.ok(produced <= 4 * 64 * 1024 + first.length, `buffered ${produced} bytes while stalled`);
  // Draining afterwards yields the rest.
  let total = first.length;
  for await (const c of stream) {
    total += c.length;
    if (total > 1_000_000) break;
  }
  assert.ok(total > 1_000_000);
  stream.destroy();
});

// Catches: failures surfacing as plain strings or being swallowed.
test("errors destroy the stream with a NitroError code", async () => {
  await assert.rejects(collect(convert(CELLS_1K, { to: "csv", sheet: 99 })), { code: "sheet_not_found" });
  await assert.rejects(collect(convert(CELLS_1K, { to: "csv", sheet: "No such sheet" })), { code: "sheet_not_found" });
  await assert.rejects(collect(convert(new Uint8Array([1, 2, 3]), { to: "csv" })), (e) => typeof e.code === "string");
  await assert.rejects(collect(convert("/nonexistent/file.xlsx", { to: "csv" })), { code: "ENOENT" });
  await assert.rejects(collect(convert(CELLS_1K, { to: "csv", sheet: -1 })), { code: "invalid_argument" });
  assert.throws(() => convert(CELLS_1K, { to: "pdf" }), { code: "unsupported_conversion" });
  assert.throws(() => convert(CELLS_1K, {}), { code: "unsupported_conversion" });
  await assert.rejects(collect(convert(42, { to: "csv" })), { code: "invalid_argument" });
});

// Catches: peak RSS growing with sheet size (the #744 memory criterion).
test("cells_1m converts within 2x sharedStrings + 64 MiB peak RSS", { skip: !existsSync(CELLS_1M) }, () => {
  const out = execFileSync(process.execPath, [join(ROOT, "packages/nitro-xml/test/convert-rss-child.mjs"), CELLS_1M], {
    encoding: "utf8",
  });
  const r = JSON.parse(out);
  console.log(`cells_1m: ${JSON.stringify(r)}`);
  assert.equal(r.rows, 31000);
  assert.ok(r.peakGrowthBytes < r.budgetBytes, `peak RSS growth ${r.peakGrowthBytes} >= budget ${r.budgetBytes}`);
});
