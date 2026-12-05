// SPDX-License-Identifier: MIT
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import ts from "typescript";
import { checkInputSize } from "../../nitro-xml/loader/formats.js";

const source = readFileSync(new URL("../src/NitroViewer.tsx", import.meta.url), "utf8");
const js = ts.transpileModule(source, {
  compilerOptions: { module: ts.ModuleKind.CommonJS, jsx: ts.JsxEmit.ReactJSX },
}).outputText;

// Mounts a React NitroViewer over a fake `nitro-docx` element that records its attributes and listeners.
async function mount(props) {
  const attrs = new Map();
  const listeners = new Map();
  const el = {
    style: {},
    setAttribute: (k, v) => attrs.set(k, String(v)),
    removeAttribute: (k) => attrs.delete(k),
    remove() {},
    addEventListener: (type, fn) => listeners.set(type, fn),
    removeEventListener: (type) => listeners.delete(type),
    loadBuffer: async () => {},
    document: { tick: async () => {} },
  };
  let refCount = 0;
  const react = {
    forwardRef: (fn) => fn,
    useRef: (value) => ({ current: refCount++ === 0 ? { replaceChildren() {} } : value }),
    useEffect: (fn) => fn(),
    useImperativeHandle: () => {},
  };
  const loader = { checkInputSize, defineNitroXlsx() {}, defineNitroDocx() {}, defineNitroPptx() {} };
  const exports = {};
  const previous = { document: globalThis.document };
  globalThis.document = { createElement: () => el };
  try {
    new Function("require", "exports", js)((name) => {
      if (name === "react") return react;
      if (name === "react/jsx-runtime") return { jsx: () => ({}) };
      if (name === "nitro-xml/loader") return loader;
      throw new Error(name);
    }, exports);
    exports.NitroViewer({ file: new ArrayBuffer(0), fileName: "a.docx", ...props }, {});
    await new Promise((r) => setImmediate(r));
    return { attrs, emit: (type, detail) => listeners.get(type)?.({ detail }) };
  } finally {
    Object.assign(globalThis, previous);
  }
}

test("mode view reaches the element and viewActions arrays are joined into view-actions", async () => {
  // Catches: mode="view" being coerced to "embedded", or an array viewActions reaching the element as "[object Object]" or a bare first item.
  const { attrs } = await mount({ mode: "view", viewActions: ["download", "edit"], fileName: "Q3 report.docx" });
  assert.equal(attrs.get("mode"), "view");
  assert.equal(attrs.get("view-actions"), "download,edit");
  assert.equal(attrs.get("file-name"), "Q3 report.docx");
});

test("nitro-request-edit reaches onRequestEdit with the element", async () => {
  // Catches: the "Open in editor" event never being listened for, so the host's edit hand-off silently does nothing.
  const calls = [];
  const { emit } = await mount({ mode: "view", onRequestEdit: (el) => calls.push(el) });
  emit("nitro-request-edit", undefined);
  assert.equal(calls.length, 1);
  assert.equal(typeof calls[0].setAttribute, "function");
});
