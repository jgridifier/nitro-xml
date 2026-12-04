// SPDX-License-Identifier: MIT
// Mounts the real NitroViewer with Vue's renderer over a fake element (no DOM), so the
// attribute and event wiring for mode="view" runs end to end through the component.
import { test } from "node:test";
import assert from "node:assert/strict";
import { createRenderer, createVNode } from "vue";
import { NitroViewer } from "../dist/index.js";

// The loader defines custom elements at import time; a no-op registry is enough here.
globalThis.HTMLElement ??= class {};
globalThis.customElements ??= { define() {}, get() {} };

function fakeElement(tag) {
  return { tag, style: {}, attrs: new Map(), listeners: new Map(), replaceChildren() {}, remove() {},
    setAttribute(k, v) { this.attrs.set(k, String(v)); },
    removeAttribute(k) { this.attrs.delete(k); },
    addEventListener(type, fn) { this.listeners.set(type, fn); },
    removeEventListener(type) { this.listeners.delete(type); },
    loadBuffer: async () => {},
    loadUrl: async () => {},
    document: { tick: async () => {} } };
}

async function mount(props) {
  const created = [];
  globalThis.document = { createElement: (tag) => { const el = fakeElement(tag); created.push(el); return el; } };
  const renderer = createRenderer({
    createElement: (tag) => ({ tag, style: {}, replaceChildren() {}, remove() {} }),
    createText: (text) => ({ text }),
    createComment: (text) => ({ text }),
    setText() {}, setElementText() {}, insert() {}, remove() {},
    parentNode: () => null, nextSibling: () => null, patchProp() {},
  });
  renderer.render(createVNode(NitroViewer, props), { tag: "root" });
  // onMounted -> open() awaits the loader import before it creates the element.
  for (let i = 0; i < 500 && created.length === 0; i++) await new Promise((r) => setImmediate(r));
  assert.equal(created.length, 1, "NitroViewer never created its element");
  return created[0];
}

test("mode view, viewActions array and fileName reach the element as attributes", async () => {
  // Catches: mode="view" coerced to "embedded", or a viewActions array reaching view-actions as "[object Object]" or only its first item.
  const el = await mount({ src: "a.docx", mode: "view", viewActions: ["download", "edit"], fileName: "Q3 report.docx" });
  assert.equal(el.attrs.get("mode"), "view");
  assert.equal(el.attrs.get("view-actions"), "download,edit");
  assert.equal(el.attrs.get("file-name"), "Q3 report.docx");
});

test("nitro-request-edit is emitted as request-edit", async () => {
  // Catches: the "Open in editor" event never being forwarded, so a Vue host's @request-edit handler never runs.
  const calls = [];
  const el = await mount({ src: "a.docx", mode: "view", onRequestEdit: (node) => calls.push(node) });
  el.listeners.get("nitro-request-edit")({});
  assert.equal(calls.length, 1);
  assert.equal(calls[0], el);
});
