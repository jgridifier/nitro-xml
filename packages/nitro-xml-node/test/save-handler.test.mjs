// SPDX-License-Identifier: MIT
import test from "node:test";
import assert from "node:assert/strict";
import http from "node:http";
import { mkdtemp, readdir, readFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createHash } from "node:crypto";
import { createSaveHandler, verifyWebhook, signWebhook, NitroSaveError } from "../dist/index.js";

// Minimal stored-ZIP writer (CRC left 0; the handler checks structure, not entry data).
function zip(names) {
  const enc = new TextEncoder(); const local = []; const central = []; let off = 0;
  for (const n of names) {
    const nb = enc.encode(n);
    const l = Buffer.alloc(30 + nb.length); l.writeUInt32LE(0x04034b50, 0); l.writeUInt16LE(nb.length, 26); nb.forEach((c, i) => (l[30 + i] = c));
    const c = Buffer.alloc(46 + nb.length); c.writeUInt32LE(0x02014b50, 0); c.writeUInt16LE(nb.length, 28); c.writeUInt32LE(off, 42); nb.forEach((x, i) => (c[46 + i] = x));
    local.push(l); central.push(c); off += l.length;
  }
  const cd = Buffer.concat(central); const e = Buffer.alloc(22);
  e.writeUInt32LE(0x06054b50, 0); e.writeUInt16LE(names.length, 8); e.writeUInt16LE(names.length, 10); e.writeUInt32LE(cd.length, 12); e.writeUInt32LE(off, 16);
  return Buffer.concat([...local, cd, e]);
}
const xlsx = zip(["[Content_Types].xml", "xl/workbook.xml"]);
const post = (path, body, init = {}) => new Request(`http://x/save${path}`, { method: "POST", body, ...init });

test("oversized upload is refused with 413 before the body is fully read", async () => {
  // Catches: a save endpoint that buffers an arbitrarily large upload before checking its size.
  const handler = createSaveHandler({ root: await mkdtemp(join(tmpdir(), "ns-")), maxBytes: 1000 });
  assert.equal((await handler(post("?name=a.xlsx", xlsx, { headers: { "content-length": "5000" } }))).status, 413);
  let pulled = 0;
  const stream = new ReadableStream({ pull(c) { pulled++; c.enqueue(new Uint8Array(400)); } });
  const res = await handler(post("?name=a.xlsx", stream, { duplex: "half" }));
  assert.equal(res.status, 413);
  assert.equal((await res.json()).code, "payload_too_large");
  assert.ok(pulled <= 5, `read ${pulled} chunks of an endless stream`);
});

test("non-OOXML body is rejected with 422 and nothing is written", async () => {
  // Catches: arbitrary bytes overwriting a document because only the extension was trusted.
  const root = await mkdtemp(join(tmpdir(), "ns-"));
  const handler = createSaveHandler({ root, maxBytes: 1e6 });
  for (const body of [Buffer.from("hello"), zip(["[Content_Types].xml"])]) {
    const res = await handler(post("?name=a.xlsx", body));
    assert.equal(res.status, 422);
    assert.equal((await res.json()).code, "invalid_ooxml");
  }
  assert.deepEqual(await readdir(root), []);
});

test("path traversal and bad names are rejected", async () => {
  // Catches: ?name=../../etc/x escaping the save root.
  const root = await mkdtemp(join(tmpdir(), "ns-"));
  const handler = createSaveHandler({ root, maxBytes: 1e6 });
  assert.equal((await handler(post("?name=.hidden.xlsx", xlsx))).status, 400);
  assert.equal((await handler(post("", xlsx))).status, 400);
  const res = await handler(post("?name=../../evil.xlsx", xlsx));
  assert.equal((await res.json()).file, "evil.xlsx");
  assert.deepEqual(await readdir(root), ["evil.xlsx"]);
});

function receiver(status = 200) {
  const got = [];
  const server = http.createServer((req, res) => {
    let b = ""; req.on("data", (d) => (b += d));
    req.on("end", () => { got.push({ body: b, headers: req.headers }); res.statusCode = status; res.end(); });
  });
  return new Promise((r) => server.listen(0, "127.0.0.1", () => r({ got, url: `http://127.0.0.1:${server.address().port}/hook`, close: () => server.close() })));
}

test("valid save is atomic and the signed webhook verifies", async () => {
  // Catches: partial files visible to readers, and webhook signatures that receivers cannot verify.
  const root = await mkdtemp(join(tmpdir(), "ns-"));
  const hook = await receiver();
  const handler = createSaveHandler({ root, maxBytes: 1e6, webhook: { url: hook.url, secret: "s3cret" } });
  const res = await handler(post("?name=book.xlsx", xlsx));
  hook.close();
  const out = await res.json();
  assert.equal(res.status, 200);
  assert.deepEqual(await readdir(root), ["book.xlsx"]); // no leftover temp file
  assert.deepEqual(await readFile(join(root, "book.xlsx")), xlsx);
  assert.equal(out.sha256, createHash("sha256").update(xlsx).digest("hex"));
  assert.deepEqual(out.webhook, { ok: true, attempts: 1, status: 200 });
  const { body, headers } = hook.got[0];
  const payload = verifyWebhook(body, headers, "s3cret");
  assert.deepEqual([payload.file, payload.bytes, payload.sha256], ["book.xlsx", xlsx.length, out.sha256]);
  assert.throws(() => verifyWebhook(body, headers, "wrong"), { code: "webhook_signature_invalid" });
  assert.throws(() => verifyWebhook(body + " ", headers, "s3cret"), { code: "webhook_signature_invalid" });
  assert.throws(() => verifyWebhook(body, headers, "s3cret", { now: () => Date.now() + 10 * 60_000 }), { code: "webhook_timestamp_expired" });
  assert.throws(() => verifyWebhook(body, {}, "s3cret"), { code: "webhook_signature_missing" });
});

test("verifyWebhook accepts a Fetch Headers object and a custom tolerance", () => {
  // Catches: Fetch-style receivers (Workers, Next route handlers) not being able to verify.
  const ts = 1_700_000_000, body = '{"file":"a.docx","bytes":1,"sha256":"x","savedAt":"t"}';
  const h = new Headers({ "x-nitro-timestamp": String(ts), "x-nitro-signature": signWebhook(body, "k", ts) });
  assert.equal(verifyWebhook(body, h, "k", { now: () => (ts + 10) * 1000, toleranceSeconds: 30 }).file, "a.docx");
  assert.throws(() => verifyWebhook(body, h, "k", { now: () => (ts + 31) * 1000, toleranceSeconds: 30 }), NitroSaveError);
});

test("webhook failure is returned and reported, retried at most 3 times", async () => {
  // Catches: a failed webhook being swallowed, or retried without bound.
  const root = await mkdtemp(join(tmpdir(), "ns-"));
  const hook = await receiver(503);
  const errors = [];
  const handler = createSaveHandler({ root, maxBytes: 1e6, webhook: { url: hook.url, secret: "k", maxAttempts: 10, onError: (e, r) => errors.push([e.message, r.attempts]) } });
  const res = await handler(post("?name=b.xlsx", xlsx));
  hook.close();
  const out = await res.json();
  assert.equal(res.status, 200); // the file is saved; the webhook outcome is reported alongside
  assert.equal(out.webhook.ok, false);
  assert.equal(out.webhook.attempts, 3);
  assert.equal(hook.got.length, 3);
  assert.deepEqual(errors, [["webhook responded 503", 3]]);
});

test("a 4xx webhook answer is not retried", async () => {
  // Catches: retry storms against a receiver that is rejecting the signature.
  const hook = await receiver(401);
  const handler = createSaveHandler({ root: await mkdtemp(join(tmpdir(), "ns-")), maxBytes: 1e6, webhook: { url: hook.url, secret: "k" } });
  const out = await (await handler(post("?name=c.xlsx", xlsx))).json();
  hook.close();
  assert.equal(out.webhook.attempts, 1);
});

test("onSave sink and validate hook; sink failure is a 500 save_failed", async () => {
  // Catches: custom storage errors being reported as success.
  const seen = [];
  const ok = createSaveHandler({ onSave: (f) => seen.push(f.name), maxBytes: 1e6, validate: () => {} });
  assert.equal((await ok(post("?name=d.xlsx", xlsx))).status, 200);
  assert.deepEqual(seen, ["d.xlsx"]);
  const bad = createSaveHandler({ onSave: () => { throw new Error("disk full"); }, maxBytes: 1e6 });
  const res = await bad(post("?name=d.xlsx", xlsx));
  assert.equal(res.status, 500);
  assert.equal((await res.json()).code, "save_failed");
  const rej = createSaveHandler({ onSave: () => {}, maxBytes: 1e6, validate: () => { throw new Error("core says no"); } });
  assert.equal((await rej(post("?name=d.xlsx", xlsx))).status, 422);
  assert.equal((await ok(new Request("http://x/save", { method: "GET" }))).status, 405);
});
