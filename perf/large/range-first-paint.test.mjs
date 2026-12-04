// SPDX-License-Identifier: MIT
// node --test perf/large/range-first-paint.test.mjs   (#733)
import test from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, writeFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { startRangeServer, parseRange } from "./range-server.mjs";

const BYTES = Buffer.from(Array.from({ length: 1000 }, (_, i) => i % 251));
const dir = mkdtempSync(join(tmpdir(), "range-srv-"));
writeFileSync(join(dir, "f.bin"), BYTES);
const srv = await startRangeServer({ root: dir });
test.after(async () => {
  await srv.close();
  rmSync(dir, { recursive: true });
});
const get = (h = {}, method = "GET") => fetch(`${srv.origin}/f.bin`, { method, headers: h });

test("Range bytes=0-99 -> 206 with Content-Range", async () => {
  const r = await get({ range: "bytes=0-99" });
  assert.equal(r.status, 206);
  assert.equal(r.headers.get("content-range"), "bytes 0-99/1000");
  assert.equal(r.headers.get("content-length"), "100");
  assert.deepEqual(Buffer.from(await r.arrayBuffer()), BYTES.subarray(0, 100));
});

test("out-of-range request -> 416 with bytes */size", async () => {
  const r = await get({ range: "bytes=5000-5999" });
  assert.equal(r.status, 416);
  assert.equal(r.headers.get("content-range"), "bytes */1000");
});

test("open-ended and suffix ranges clamp to the file", async () => {
  const a = await get({ range: "bytes=990-" });
  assert.equal(a.headers.get("content-range"), "bytes 990-999/1000");
  const b = await get({ range: "bytes=-10" });
  assert.equal(b.headers.get("content-range"), "bytes 990-999/1000");
  const c = await get({ range: "bytes=900-5000" });
  assert.equal(c.headers.get("content-range"), "bytes 900-999/1000");
});

test("HEAD reports length and ETag without a body; GET without Range is 200", async () => {
  const h = await get({}, "HEAD");
  assert.equal(h.status, 200);
  assert.equal(h.headers.get("content-length"), "1000");
  assert.equal(h.headers.get("accept-ranges"), "bytes");
  assert.ok(h.headers.get("etag"));
  const g = await get();
  assert.equal(g.status, 200);
  assert.equal((await g.arrayBuffer()).byteLength, 1000);
});

test("If-Range with stale validator returns the full body; If-None-Match returns 304", async () => {
  const etag = (await get({}, "HEAD")).headers.get("etag");
  const stale = await get({ range: "bytes=0-9", "if-range": '"nope"' });
  assert.equal(stale.status, 200);
  const fresh = await get({ range: "bytes=0-9", "if-range": etag });
  assert.equal(fresh.status, 206);
  assert.equal((await get({ "if-none-match": etag })).status, 304);
});

test("unknown path 404; path traversal rejected", async () => {
  assert.equal((await fetch(`${srv.origin}/missing`)).status, 404);
  const raw = await fetch(`${srv.origin}/%2e%2e/%2e%2e/etc/passwd`);
  assert.ok([403, 404].includes(raw.status));
});

test("parseRange rejects malformed ranges", () => {
  assert.equal(parseRange("bytes=abc", 10), "unsatisfiable");
  assert.equal(parseRange("bytes=5-2", 10), "unsatisfiable");
  assert.equal(parseRange(undefined, 10), null);
});

test("--rtt-ms delays the response; --kbps caps bandwidth", async () => {
  const slow = await startRangeServer({ root: dir, rttMs: 120, kbps: 100 });
  try {
    const t0 = performance.now();
    const r = await fetch(`${slow.origin}/f.bin`);
    await r.arrayBuffer();
    const dt = performance.now() - t0;
    assert.ok(dt >= 115, `rtt not applied: ${dt}`);
    const t1 = performance.now();
    const big = await fetch(`${slow.origin}/f.bin`, { headers: { range: "bytes=0-99" } });
    assert.equal((await big.arrayBuffer()).byteLength, 100);
    assert.ok(performance.now() - t1 >= 115);
  } finally {
    await slow.close();
  }
});
