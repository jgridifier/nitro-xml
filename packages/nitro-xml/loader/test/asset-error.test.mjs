// SPDX-License-Identifier: MIT
// Catches: a failed metafile chunk load (one image that cannot be converted) putting the whole viewer on its error
// screen, or being reported nowhere. It must reach the element's error event and leave the document open.
import { describe, it } from "node:test";
import assert from "node:assert/strict";

class FakeWorker {
  postMessage(msg) {
    if (msg.type === "open") queueMicrotask(() => this.onmessage?.({ data: { type: "opened", byteLength: 3, format: "docx", t: true } }));
    if (msg.type === "original-bytes") queueMicrotask(() => this.onmessage?.({ data: { type: "original-bytes", bytes: new Uint8Array(1) } }));
  }
  terminate() {}
}
globalThis.Worker = FakeWorker;
globalThis.HTMLElement = class {
  dispatchEvent(ev) { (this.events ||= []).push(ev); return true; }
};
globalThis.CustomEvent = class { constructor(type, init) { this.type = type; Object.assign(this, init); } };
const { ViewerElement } = await import("../element.js");
const { WorkerDocument } = await import("../worker-host.js");
WorkerDocument.prototype.tick = async () => {};

const states = [];
class El extends ViewerElement {
  _surf() { this._c = { style: {} }; this._r = { style: {} }; this._m = { hidden: true, style: {} }; this._v = this; this.style = {}; }
  _tick() {}
  _show() {}
  _st(k) { states.push(k); }
}

describe("asset error", () => {
  it("is reported through the error event without the error screen or closing the document", async () => {
    const el = new El();
    await el.loadBuffer(new Uint8Array([1, 2, 3]), "a.docx");
    const doc = el.document;
    const failure = Object.assign(new Error("chunk failed"), { code: "ERR_MODULE_NOT_FOUND" });
    doc.onAssetError(failure);
    assert.equal(el.events.filter((e) => e.type === "error" && e.detail === failure).length, 1);
    assert.equal(states.includes("error"), false);
    assert.equal(el.document, doc);
    doc.dispose();
  });
});
