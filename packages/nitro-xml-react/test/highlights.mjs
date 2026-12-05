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

test("NitroViewer forwards highlight handle methods and onHighlightClick events", async () => {
  // Catches: React wrapper dropping setHighlights/clearHighlights/revealHighlight or nitro-highlight-click wiring.
  const calls = [];
  const clicks = [];
  const listeners = new Map();
  const el = {
    style: {},
    setAttribute() {},
    remove() {},
    addEventListener: (type, fn) => listeners.set(type, fn),
    removeEventListener: (type) => listeners.delete(type),
    loadBuffer: async () => {},
    document: { tick: async () => {} },
    setHighlights: async (list) => {
      calls.push(["set", list]);
      return { applied: list.map((x) => x.id), dropped: [] };
    },
    clearHighlights: async () => {
      calls.push(["clear"]);
    },
    revealHighlight: async (id) => {
      calls.push(["reveal", id]);
      return true;
    },
  };
  let refCount = 0;
  let handle;
  let cleanup;
  const react = {
    forwardRef: (fn) => fn,
    useRef: (value) => ({ current: refCount++ === 0 ? { replaceChildren() {} } : value }),
    useEffect: (fn) => {
      const ret = fn(); if (typeof ret === "function") cleanup = ret; // later effects (ribbon sync) return nothing
    },
    useImperativeHandle: (_, fn) => {
      handle = fn();
    },
  };
  const loader = { checkInputSize, defineNitroXlsx() {}, defineNitroDocx() {}, defineNitroPptx() {} };
  const exports = {};
  const previous = { document: globalThis.document };
  globalThis.document = { createElement: () => el };
  try {
    new Function("require", "exports", js)(
      (name) => {
        if (name === "react") return react;
        if (name === "react/jsx-runtime") return { jsx: () => ({}) };
        if (name === "nitro-xml/loader") return loader;
        throw new Error(name);
      },
      exports,
    );
    exports.NitroViewer(
      {
        file: new ArrayBuffer(0),
        fileName: "book.xlsx",
        onHighlightClick: (d) => clicks.push(d),
      },
      {},
    );
    await new Promise((resolve) => setImmediate(resolve));
    const res = await handle.setHighlights([{ id: "h1", range: "B11:B20" }]);
    assert.deepEqual(res, { applied: ["h1"], dropped: [] });
    assert.equal(await handle.revealHighlight("h1"), true);
    await handle.clearHighlights();
    listeners.get("nitro-highlight-click")?.({ detail: { id: "h1", range: "B11:B20" } });
    assert.deepEqual(clicks, [{ id: "h1", range: "B11:B20" }]);
    assert.deepEqual(calls, [
      ["set", [{ id: "h1", range: "B11:B20" }]],
      ["reveal", "h1"],
      ["clear"],
    ]);
    cleanup();
  } finally {
    Object.assign(globalThis, previous);
  }
});
