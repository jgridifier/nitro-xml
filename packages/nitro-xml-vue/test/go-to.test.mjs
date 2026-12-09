// SPDX-License-Identifier: MIT
// Mounts the real NitroViewer over a fake xlsx element and calls the Go To handle methods (#1060).
import { test } from "node:test";
import assert from "node:assert/strict";
import { createRenderer, defineComponent, h, ref } from "vue";
import { NitroViewer } from "../dist/index.js";

globalThis.HTMLElement ??= class {};
globalThis.customElements ??= { define() {}, get() {} };

const refusal = (code, message) => Object.assign(new Error(message), { code });

function fakeElement() {
  return {
    style: {}, replaceChildren() {}, remove() {}, setAttribute() {}, removeAttribute() {},
    addEventListener() {}, removeEventListener() {},
    loadBuffer: async () => {}, loadUrl: async () => {},
    document: { tick: async () => {} },
    getNames: async () => { throw refusal("no_document", "no document"); },
    goTo: async (t) => { throw refusal("reference_invalid", `Reference isn't valid: ${t}`); },
    recentGoTo: async () => { throw refusal("no_document", "no document"); },
    goToSpecial: async () => { throw refusal("no_cells", "No cells were found."); },
  };
}

async function mount() {
  const created = [];
  globalThis.document = { createElement: () => { const el = fakeElement(); created.push(el); return el; } };
  const renderer = createRenderer({
    createElement: (tag) => ({ tag, style: {}, replaceChildren() {}, remove() {} }),
    createText: (text) => ({ text }),
    createComment: (text) => ({ text }),
    setText() {}, setElementText() {}, insert() {}, remove() {},
    parentNode: () => null, nextSibling: () => null, patchProp() {},
  });
  const handle = ref(null);
  const Parent = defineComponent({ render: () => h(NitroViewer, { ref: handle, src: "a.xlsx" }) });
  renderer.render(h(Parent), { tag: "root" });
  for (let i = 0; i < 500 && created.length === 0; i++) await new Promise((r) => setImmediate(r));
  assert.equal(created.length, 1, "NitroViewer never created its element");
  return handle.value;
}

test("Go To handle methods reject with the element's own error code", async () => {
  // Catches: getNames, goTo, recentGoTo or goToSpecial swallowing the element's rejection or replacing its code
  const handle = await mount();
  await assert.rejects(handle.goTo("Nowhere"), { code: "reference_invalid" });
  await assert.rejects(handle.getNames(), { code: "no_document" });
  await assert.rejects(handle.recentGoTo(), { code: "no_document" });
  await assert.rejects(handle.goToSpecial({ type: "blanks" }), { code: "no_cells" });
});
