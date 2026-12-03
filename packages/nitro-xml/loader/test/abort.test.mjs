// SPDX-License-Identifier: MIT
// Catches: an abandoned open leaving the worker parsing/leaked, firing `error`, or wedging the element.
import { describe, it } from "node:test";
import assert from "node:assert/strict";

const live = new Set();
let made = 0;
let hang = false;
class FakeWorker {
  constructor() { made++; live.add(this); }
  postMessage(msg) {
    if (msg.type === "original-bytes") {
      queueMicrotask(() => this.onmessage?.({ data: { type: "original-bytes", bytes: new Uint8Array(1) } }));
    }
    if (msg.type === "open" && !hang) {
      queueMicrotask(() => this.onmessage?.({ data: { type: "opened", byteLength: msg.bytes.length, format: "docx", t: true } }));
    }
  }
  terminate() { live.delete(this); }
}
globalThis.Worker = FakeWorker;
globalThis.HTMLElement = class {
  dispatchEvent(ev) { (this.events ||= []).push(ev); return true; }
};
globalThis.CustomEvent = class { constructor(type, init) { this.type = type; Object.assign(this, init); } };
const { ViewerElement } = await import("../element.js");
const { takePrewarmedWorker } = await import("../bootstrap.js");
const { WorkerDocument } = await import("../worker-host.js");
// The fake worker never answers take-frame; the post-open ready/load milestones would wait on it for 120 s.
WorkerDocument.prototype.tick = async () => {};

class El extends ViewerElement {
  _surf() { this._c = { style: {} }; this._r = { style: {} }; this._m = { hidden: true, style: {} }; this._v = this; this.style = {}; }
  _tick() {}
  _show() {}
  _st() {} // no DOM here for the loading skeleton
}
const bytes = () => new Uint8Array([1, 2, 3]);

describe("open abort (#738)", () => {
  it("rejects AbortError mid-open, replaces the worker, no error event, element reusable", async () => {
    const el = new El();
    const ac = new AbortController();
    hang = true;
    const p = el.loadBuffer(bytes(), "a.docx", { signal: ac.signal });
    await new Promise((r) => setTimeout(r, 10));
    const before = made;
    ac.abort();
    await assert.rejects(p, (e) => e.name === "AbortError" && e.code === "aborted");
    assert.equal((el.events || []).filter((e) => e.type === "error").length, 0);
    assert.equal(el.document, null);
    assert.ok(made > before, "a replacement worker is created");
    assert.equal(live.size, 1, "exactly one live worker (the parked replacement)");
    hang = false;
    await el.loadBuffer(bytes(), "b.docx");
    assert.ok(el.document);
    assert.ok(live.size <= 2, "no leaked workers after reuse");
    el.document.dispose();
    takePrewarmedWorker()?.terminate();
  });

  it("pre-aborted signal rejects without creating a worker", async () => {
    const el = new El();
    const n = made;
    await assert.rejects(el.loadBuffer(bytes(), "a.docx", { signal: AbortSignal.abort() }), { name: "AbortError" });
    assert.equal(made, n);
  });

  it("loadUrl abort cancels the fetch, issues no further fetches, then loadBuffer succeeds", async () => {
    const urls = [];
    globalThis.fetch = (u, init) => {
      urls.push(u);
      return new Promise((_, rej) => init.signal.addEventListener("abort", () => rej(init.signal.reason)));
    };
    const el = new El();
    const ac = new AbortController();
    const p = el.loadUrl("http://x/a.docx", { signal: ac.signal });
    await new Promise((r) => setTimeout(r, 10));
    ac.abort();
    await assert.rejects(p, { name: "AbortError" });
    await new Promise((r) => setTimeout(r, 20));
    assert.equal(urls.length, 1);
    assert.equal((el.events || []).filter((e) => e.type === "error").length, 0);
    await el.loadBuffer(bytes(), "b.docx");
    assert.ok(el.document);
  });

  it("aborting a second load preserves the previous document and emits no error", async () => {
    const el = new El();
    await el.loadBuffer(bytes(), "first.docx");
    const prev = el.document;
    assert.ok(prev);
    const ac = new AbortController();
    hang = true;
    el.events.length = 0;
    const p = el.loadBuffer(bytes(), "second.docx", { signal: ac.signal });
    await new Promise((r) => setTimeout(r, 10));
    ac.abort();
    await assert.rejects(p, { name: "AbortError" });
    hang = false;
    assert.equal(el.document, prev, "previous document stays live after abort");
    assert.equal(el.events.filter((e) => e.type === "error" || e.type === "nitro-error").length, 0);
    prev.dispose();
    takePrewarmedWorker()?.terminate();
  });
});
