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

// Mounts a React NitroViewer whose element is a fake `nitro-docx` (no slide show methods) or `nitro-pptx`.
async function mount(fileName, extra = {}) {
  const slides = [];
  const listeners = new Map();
  const el = {
    style: {}, setAttribute() {}, remove() {},
    addEventListener: (type, fn) => listeners.set(type, fn),
    removeEventListener: (type) => listeners.delete(type),
    loadBuffer: async () => {},
    document: { tick: async () => {} },
    ...extra,
  };
  let refCount = 0;
  let handle;
  const react = {
    forwardRef: (fn) => fn,
    useRef: (value) => ({ current: refCount++ === 0 ? { replaceChildren() {} } : value }),
    useEffect: (fn) => fn(),
    useImperativeHandle: (_, fn) => { handle = fn(); },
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
    exports.NitroViewer(
      { file: new ArrayBuffer(0), fileName, onSlideShow: (d) => slides.push(d) },
      {},
    );
    await new Promise((r) => setImmediate(r));
    return { handle, slides, emit: (type, detail) => listeners.get(type)?.({ detail }) };
  } finally {
    Object.assign(globalThis, previous);
  }
}

test("startSlideShow and endSlideShow reject with unsupported_format on a non-pptx element", async () => {
  // Catches: slide show calls on a docx/xlsx host silently resolving (a no-op) instead of rejecting.
  const { handle } = await mount("a.docx");
  await assert.rejects(handle.startSlideShow(), { code: "unsupported_format" });
  await assert.rejects(handle.endSlideShow(), { code: "unsupported_format" });
});

test("startSlideShow forwards options to nitro-pptx and nitro-slideshow reaches onSlideShow", async () => {
  // Catches: the React handle dropping `from` or the nitro-slideshow listener not being attached.
  const calls = [];
  const { handle, slides, emit } = await mount("deck.pptx", {
    startSlideShow: async (opts) => { calls.push(["start", opts]); },
    endSlideShow: async () => { calls.push(["end"]); },
  });
  await handle.startSlideShow({ from: 2 });
  await handle.endSlideShow();
  assert.deepEqual(calls, [["start", { from: 2 }], ["end"]]);
  emit("nitro-slideshow", { state: "start", slide: 2 });
  assert.deepEqual(slides, [{ state: "start", slide: 2 }]);
});
