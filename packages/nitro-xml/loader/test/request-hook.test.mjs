// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { makeRequest } from "../lazy/request.js";
import { loadUrl } from "../lazy/load-url.js";

const TOKEN = "s3cr3t-token-xyz";
const ok = () => new Response(new Uint8Array(4), { headers: { "content-length": "4" } });

describe("request hook (#754)", () => {
  it("applies headers to every request, including Range reads", async () => {
    // Catches: auth headers dropped on follow-up range requests.
    const seen = [];
    const req = makeRequest({
      headers: { Authorization: `Bearer ${TOKEN}` },
      fetch: async (u, init) => { seen.push(new Headers(init.headers)); return ok(); },
    });
    await req("https://x/a.xlsx", {});
    await req("https://x/a.xlsx", { headers: { Range: "bytes=0-9" } });
    await req("https://x/a.xlsx", { headers: { Range: "bytes=10-19" } });
    assert.equal(seen.length, 3);
    for (const h of seen) assert.equal(h.get("authorization"), `Bearer ${TOKEN}`);
    assert.equal(seen[2].get("range"), "bytes=10-19");
  });
  it("calls a headers function per request", async () => {
    let n = 0;
    const seen = [];
    const req = makeRequest({
      headers: () => ({ "x-n": String(++n) }),
      fetch: async (u, init) => { seen.push(new Headers(init.headers).get("x-n")); return ok(); },
    });
    await req("u", {}); await req("u", {});
    assert.deepEqual(seen, ["1", "2"]);
  });
  it("hook throw rejects loadUrl with the thrown error as cause, without leaking the token", async () => {
    // Catches: swallowed hook errors or credentials echoed into messages.
    const boom = new Error("token refresh failed");
    const el = { _ok: () => true, _st() {}, _fail() {}, loadBuffer() { throw new Error("must not open"); } };
    globalThis.WebAssembly ??= {};
    let err;
    try {
      await loadUrl(el, "https://x/a.xlsx?t=1", { headers: () => { throw boom; } });
    } catch (e) { err = e; }
    assert.ok(err, "must reject");
    assert.equal(err.code, "request_hook_failed");
    assert.equal(err.cause, boom);
    assert.ok(!`${err.message}${err.stack}`.includes(TOKEN));
  });
  it("fetch hook throw carries cause; token not in error text", async () => {
    const boom = new Error("denied");
    const req = makeRequest({ headers: { Authorization: TOKEN }, fetch: async () => { throw boom; } });
    await assert.rejects(req("u", {}), (e) => e.cause === boom && e.code === "request_hook_failed" && !e.message.includes(TOKEN));
  });
  it("rejects a non-function fetch", () => {
    assert.throws(() => makeRequest({ fetch: "nope" }), (e) => e.code === "request_hook_failed");
  });
});
