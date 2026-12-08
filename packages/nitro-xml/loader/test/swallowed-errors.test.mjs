// SPDX-License-Identifier: MIT
// Catches: a failure that the loader's lazy paths used to discard (`.catch(() => {})`) vanishing, or being reported twice.
import { describe, it } from "node:test";
import assert from "node:assert/strict";

class Node_ {
  constructor(tag) { this.tag = tag; this.kids = []; this.dataset = {}; this.style = { setProperty() {} }; }
  setAttribute(k, v) { this[`@${k}`] = v; }
  append(...k) { this.kids.push(...k); }
  prepend(...k) { this.kids.unshift(...k); }
  replaceChildren() { this.kids = []; }
  querySelector() { return null; }
  click() {}
}
globalThis.document = { createElement: (t) => new Node_(t) };
globalThis.HTMLElement = class { dispatchEvent(ev) { (this.events ||= []).push(ev); return true; } };
globalThis.CustomEvent = class { constructor(type, init) { this.type = type; Object.assign(this, init); } };
const { ViewerElement } = await import("../element.js");
const states = await import("../lazy/states.js");
const viewStates = await import("../lazy/view/states.js");
const { createExtensionSync } = await import("../lazy/ext-sync.js");
const { copyText, copyOrCut } = await import("../lazy/clipboard-copy.js");
const { reportTick, tickPainted, tickReported } = await import("../lazy/tick-report.js");

const flush = () => new Promise((r) => setTimeout(r, 0));
const find = (n, pred) => (pred(n) ? n : (n.kids || []).map((k) => find(k, pred)).find(Boolean));

class Host extends ViewerElement {
  constructor() { super(); this._m = new Node_("div"); this._s = new Node_("root"); this.localName = "nitro-docx"; this._stk = "error"; }
  _surf() {}
  _st() {}
  _show() {}
}
const failing = (code) => Object.assign(new Error("boom"), { code });
/** A host whose reload/open fails the way the real ones do: through `_fail` first, then rejecting with the same error. */
function failingHost() {
  const h = new Host();
  const fail = async () => { const e = failing("fetch_failed"); h._fail(e); throw e; };
  h._rt = fail;
  h.loadFile = fail;
  return h;
}
const count = (h, type) => (h.events || []).filter((e) => e.type === type).length;

describe("failed retry and failed open", () => {
  for (const [name, mod] of [["states", states], ["view states", viewStates]]) {
    it(`${name}: Try again and Browse each report once`, async () => {
      const h = failingHost();
      mod.render(h, "error", failing("fetch_failed"));
      const retry = find(h._m, (n) => n["@data-nx-retry"] === "");
      retry.onclick();
      await flush();
      assert.equal(count(h, "error"), 1);
      h._reportedErrors = new WeakSet();
      h.events = [];
      h._stk = "empty";
      mod.render(h, "empty");
      const input = find(h._m, (n) => n.tag === "input");
      input.files = [{ name: "a.docx" }];
      input.onchange();
      await flush();
      assert.equal(count(h, "error"), 1);
    });
  }
});

describe("clipboard", () => {
  const setClipboard = (cb) => Object.defineProperty(globalThis, "navigator", { value: { clipboard: cb }, configurable: true });
  const host = () => { const got = []; return { got, el: { _emitError: (e) => got.push(e), dispatchEvent: (ev) => got.push(ev) } }; };

  it("a refused write is reported as clipboard_denied and does not throw", async () => {
    const cause = new Error("NotAllowedError");
    setClipboard({ writeText: () => Promise.reject(cause) });
    const { got, el } = host();
    assert.equal(await copyText(el, "hi"), false);
    assert.equal(got.length, 1);
    assert.equal(got[0].code, "clipboard_denied");
    assert.equal(got[0].cause, cause);
  });

  it("a missing clipboard API is reported once as clipboard_unavailable", async () => {
    setClipboard(undefined);
    const { got, el } = host();
    assert.equal(await copyText(el, "hi"), false);
    assert.deepEqual(got.map((e) => e.code), ["clipboard_unavailable"]);
  });

  it("Cut deletes only after the write succeeded; Copy fires nitro-copy either way", async () => {
    // Catches: Cut deleting the selection when the clipboard write failed, leaving the text nowhere
    let removed = 0;
    const remove = async () => void removed++;
    setClipboard({ writeText: () => Promise.reject(new Error("denied")) });
    let h = host();
    await copyOrCut(h.el, "t", remove);
    assert.equal(removed, 0);
    assert.deepEqual(h.got.map((e) => e.code || e.type), ["clipboard_denied", "nitro-copy"]);
    setClipboard(undefined);
    h = host();
    await copyOrCut(h.el, "t", remove);
    assert.equal(removed, 0);
    setClipboard({ writeText: async () => {} });
    h = host();
    await copyOrCut(h.el, "t", remove);
    assert.equal(removed, 1);
    assert.deepEqual(h.got.map((e) => e.type), ["nitro-copy"]);
  });
});

describe("extension sync", () => {
  it("a throwing registration and dispose emit nitro-error with code, extension id and kind; later updates still apply", async () => {
    const events = [];
    const el = {
      dispatchEvent: (ev) => events.push(ev),
      configureCommands: async () => {},
      closePane: async () => {},
      openPane: async () => {},
      registerContextItem: async () => ({ dispose() {} }),
      registerPane: async () => ({ dispose() {} }),
      registerCommand: async (d) => {
        if (d.label === "bad") throw new Error("nope");
        return { dispose: () => { if (d.label === "dies") throw new Error("stuck"); } };
      },
    };
    const calls = [];
    const s = createExtensionSync(el, (e) => calls.push(e));
    s.update({ commands: [{ id: "acme.a", label: "bad", onClick() {} }, { id: "acme.b", label: "dies", onClick() {} }] });
    await flush();
    s.update({ commands: [{ id: "acme.a", label: "fixed", onClick() {} }] });
    await flush();
    const detail = events.map((e) => e.detail);
    assert.deepEqual(detail.map((d) => [d.code, d.extensionId, d.kind]), [
      ["extension_register_failed", "acme.a", "command"],
      ["extension_dispose_failed", "acme.b", "command"],
    ]);
    assert.equal(calls.length, 2);
    assert.equal(events.every((e) => e.type === "nitro-error"), true);
    s.update({ commands: [{ id: "acme.a", label: "fixed", onClick() {} }, { id: "acme.c", label: "c", onClick() {} }] });
    await flush();
    assert.equal(events.length, 2, "a later update registers without a further report");
  });
});

describe("paint tick", () => {
  it("a burst of rejected ticks reports once; the next painted frame re-arms it", async () => {
    const errors = [];
    const doc = { _worker: {}, onError: (e) => errors.push(e), tick: () => Promise.reject(new Error("tick")) };
    tickReported(doc); tickReported(doc); tickReported(doc);
    await flush();
    assert.equal(errors.length, 1);
    tickPainted(doc);
    tickReported(doc);
    await flush();
    assert.equal(errors.length, 2);
    doc._worker = null;
    tickPainted(doc);
    reportTick(doc, new Error("disposed"));
    assert.equal(errors.length, 2, "a disposed document stays quiet");
  });
});
