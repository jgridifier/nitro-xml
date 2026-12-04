// SPDX-License-Identifier: MIT
// Catches: range handler serving files outside `root` (../, %2e%2e, symlink escape), leaking
// bodies on authorize rejection, or mis-answering Range requests the React range source relies on.
import assert from "node:assert/strict";
import http from "node:http";
import { mkdtempSync, mkdirSync, writeFileSync, symlinkSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, describe, test } from "node:test";
import { createRangeHandler } from "../src/index.js";

const tmp = mkdtempSync(join(tmpdir(), "nitro-range-"));
const root = join(tmp, "root");
const outside = join(tmp, "outside");
mkdirSync(join(root, "sub"), { recursive: true });
mkdirSync(outside);
const DATA = Buffer.from("0123456789abcdefghij");
writeFileSync(join(root, "a.bin"), DATA);
writeFileSync(join(root, "sub", "b.bin"), "bee");
writeFileSync(join(root, "empty.bin"), "");
writeFileSync(join(outside, "secret.txt"), "TOP-SECRET");
symlinkSync(outside, join(root, "escape"));
symlinkSync(join(outside, "secret.txt"), join(root, "link.txt"));
symlinkSync(join(root, "a.bin"), join(root, "inner-link.bin"));

function serve(handler) {
  return new Promise((ok) => {
    const server = http.createServer((req, res) => handler(req, res));
    server.listen(0, "127.0.0.1", () => ok({ server, port: server.address().port }));
  });
}

function request(port, path, { method = "GET", headers = {} } = {}) {
  return new Promise((ok, bad) => {
    const req = http.request({ host: "127.0.0.1", port, path, method, headers }, (res) => {
      const chunks = [];
      res.on("data", (c) => chunks.push(c));
      res.on("end", () => ok({ status: res.statusCode, headers: res.headers, body: Buffer.concat(chunks) }));
    });
    req.on("error", bad);
    req.end();
  });
}

describe("createRangeHandler", () => {
  const authorized = [];
  let s;
  let sCors;
  before(async () => {
    s = await serve(createRangeHandler({ root, authorize: async (_req, p) => {
      authorized.push(p);
      if (p.startsWith("sub/")) throw new Error("denied: secret reason");
    } }));
    sCors = await serve(createRangeHandler({ root, cors: true }));
  });
  after(() => {
    s.server.close();
    sCors.server.close();
    rmSync(tmp, { recursive: true, force: true });
  });

  test("path traversal and symlink escapes return 404 without leaking", async () => {
    for (const p of ["/../outside/secret.txt", "/%2e%2e/outside/secret.txt", "/%2E%2E%2foutside%2fsecret.txt",
      "/escape/secret.txt", "/link.txt", "/a.bin%00", "/..%5coutside", "/%zz", "/"]) {
      authorized.length = 0;
      const r = await request(s.port, p);
      assert.equal(r.status, 404, p);
      assert.ok(!r.body.toString().includes("TOP-SECRET"), p);
    }
  });

  test("symlink that stays inside root is served", async () => {
    const r = await request(s.port, "/inner-link.bin");
    assert.equal(r.status, 200);
    assert.deepEqual(r.body, DATA);
  });

  test("authorize runs before fs access; rejection is 403 with an empty body", async () => {
    authorized.length = 0;
    const r = await request(s.port, "/sub/b.bin");
    assert.equal(r.status, 403);
    assert.equal(r.body.length, 0);
    assert.deepEqual(authorized, ["sub/b.bin"]);
    // Authorize also guards non-existent paths (no existence oracle through 404 vs 403).
    assert.equal((await request(s.port, "/sub/missing.bin")).status, 403);
  });

  test("full GET, HEAD, Accept-Ranges and strong ETag", async () => {
    const g = await request(s.port, "/a.bin");
    assert.equal(g.status, 200);
    assert.deepEqual(g.body, DATA);
    assert.equal(g.headers["accept-ranges"], "bytes");
    assert.match(g.headers.etag, /^"[0-9a-f]+-[0-9a-f]+"$/);
    const h = await request(s.port, "/a.bin", { method: "HEAD" });
    assert.equal(h.status, 200);
    assert.equal(h.headers["content-length"], String(DATA.length));
    assert.equal(h.headers.etag, g.headers.etag);
    assert.equal(h.body.length, 0);
    const n = await request(s.port, "/a.bin", { headers: { "If-None-Match": g.headers.etag } });
    assert.equal(n.status, 304);
  });

  test("206 for start-end, open-ended and suffix ranges", async () => {
    const cases = [["bytes=2-5", "2345", "bytes 2-5/20"], ["bytes=15-", "fghij", "bytes 15-19/20"],
      ["bytes=-3", "hij", "bytes 17-19/20"], ["bytes=18-999", "ij", "bytes 18-19/20"]];
    for (const [range, body, cr] of cases) {
      const r = await request(s.port, "/a.bin", { headers: { Range: range } });
      assert.equal(r.status, 206, range);
      assert.equal(r.body.toString(), body);
      assert.equal(r.headers["content-range"], cr);
      assert.equal(r.headers["content-length"], String(body.length));
    }
  });

  test("If-Range with a stale validator returns the whole file", async () => {
    const r = await request(s.port, "/a.bin", { headers: { Range: "bytes=0-1", "If-Range": '"stale"' } });
    assert.equal(r.status, 200);
    assert.equal(r.body.length, DATA.length);
  });

  test("policy: multi-range and unsatisfiable ranges are 416; malformed is 400", async () => {
    for (const range of ["bytes=0-1,4-5", "bytes=20-", "bytes=99-100", "bytes=-0"]) {
      const r = await request(s.port, "/a.bin", { headers: { Range: range } });
      assert.equal(r.status, 416, range);
      assert.equal(r.headers["content-range"], "bytes */20");
    }
    for (const range of ["bytes=5-2", "items=0-1", "bytes=-", "bytes=a-b"]) {
      assert.equal((await request(s.port, "/a.bin", { headers: { Range: range } })).status, 400, range);
    }
  });

  test("empty file: full GET works, any range is 416", async () => {
    assert.equal((await request(s.port, "/empty.bin")).status, 200);
    assert.equal((await request(s.port, "/empty.bin", { headers: { Range: "bytes=0-0" } })).status, 416);
  });

  test("directories and other methods", async () => {
    assert.equal((await request(s.port, "/sub")).status, 404);
    assert.equal((await request(sCors.port, "/a.bin", { method: "POST" })).status, 405);
  });

  test("cors exposes Content-Range, Content-Length, ETag, Accept-Ranges", async () => {
    for (const path of ["/a.bin", "/missing", "/%2e%2e/x"]) {
      const r = await request(sCors.port, path, { headers: { Range: "bytes=0-1" } });
      const expose = r.headers["access-control-expose-headers"];
      for (const h of ["Content-Range", "Content-Length", "ETag", "Accept-Ranges"]) assert.ok(expose.includes(h), `${path} ${h}`);
      assert.equal(r.headers["access-control-allow-origin"], "*");
    }
    const pre = await request(sCors.port, "/a.bin", { method: "OPTIONS" });
    assert.equal(pre.status, 204);
    assert.ok(pre.headers["access-control-allow-headers"].includes("Range"));
    const noCors = await request(s.port, "/a.bin");
    assert.equal(noCors.headers["access-control-expose-headers"], undefined);
  });

  test("bad options throw with a code", () => {
    assert.throws(() => createRangeHandler({}), { code: "NITRO_NODE_BAD_OPTIONS" });
    assert.throws(() => createRangeHandler({ root, authorize: 1 }), { code: "NITRO_NODE_BAD_OPTIONS" });
  });
});
