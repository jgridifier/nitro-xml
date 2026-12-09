// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, copyFileSync, writeFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { createFind } from "../lazy/view/find.js";
import { lfw } from "../lazy/load-fonts.js";
import { preload } from "../lazy/preload.js";

describe("loader failures are reported, not discarded (#1127)", () => {
  it("a failed EMF/WMF conversion reaches the viewer's error event with its own code", async () => {
    // Catches: a failed metafile conversion leaving the image blank with no error event
    const dir = mkdtempSync(join(tmpdir(), "nx-mf-"));
    try {
      const pkg = join(dir, "node_modules", "emf-converter");
      mkdirSync(pkg, { recursive: true });
      writeFileSync(join(pkg, "package.json"), '{"name":"emf-converter","type":"module","main":"index.js"}');
      writeFileSync(join(pkg, "index.js"), 'export const convertMetafileToDataUrl = () => Promise.reject(new Error("bad emf"));');
      copyFileSync(new URL("../lazy/metafile-resolve.js", import.meta.url), join(dir, "metafile-resolve.js"));
      const { scheduleMetafileAttr } = await import(pathToFileURL(join(dir, "metafile-resolve.js")).href);
      const got = await new Promise((resolve) => {
        const host = { _emitError: resolve };
        scheduleMetafileAttr({ isConnected: true, getRootNode: () => ({ host }) }, "nitro-metafile:emf;base64,AAAA");
      });
      assert.equal(got.code, "metafile_convert_failed");
      assert.equal(got.message, "bad emf");
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("a font that fails to load in the worker is posted as an open warning", async () => {
    // Catches: a worker font load failure being swallowed, so text silently renders in a fallback face
    const posted = [];
    const saved = { self: globalThis.self, FontFace: globalThis.FontFace };
    globalThis.self = { fonts: { add() {} }, postMessage: (m) => posted.push(m) };
    globalThis.FontFace = class {
      load() {
        return Promise.reject(new Error("net down"));
      }
    };
    try {
      await lfw([{ family: "Acme", url: "https://example.test/a.woff2" }]);
    } finally {
      globalThis.self = saved.self;
      globalThis.FontFace = saved.FontFace;
    }
    assert.equal(posted.length, 1);
    assert.equal(posted[0].type, "progress");
    assert.equal(posted[0].warning.code, "font_load_failed");
    assert.match(posted[0].warning.message, /Acme.*net down/);
  });

  it("a failed find query rejects to its caller and the queue keeps running", async () => {
    // Catches: one failed find query poisoning the queue chain so every later query or step is dropped
    let calls = 0;
    const io = {
      sa: async () => {
        if (++calls === 1) throw new Error("find-query refused");
        return {};
      },
      repaint: async () => {},
      tabs: () => [],
      go: async () => {},
      changed() {},
      selected() {},
    };
    const host = { _r: null, shellAction: async () => ({ ui: { find: { matches: [] } } }) };
    const f = createFind(host, "xlsx", io);
    await assert.rejects(f.run("abc"), /find-query refused/);
    await f.run("abd");
    assert.equal(calls, 2);
  });

  it("preload() rejects with wasm_preload_failed when the module does not compile, and still parks a worker", async () => {
    // Catches: a failed wasm compile in preload() resolving to null, so a host awaiting it never learns the module is unusable
    const sent = [];
    const SavedWorker = globalThis.Worker;
    globalThis.Worker = class {
      postMessage(m) {
        sent.push(m.type);
      }
    };
    try {
      await assert.rejects(preload({ module: new Uint8Array([1, 2, 3]) }), (e) => {
        assert.equal(e.code, "wasm_preload_failed");
        assert.ok(e.cause instanceof Error);
        return true;
      });
    } finally {
      globalThis.Worker = SavedWorker;
    }
    assert.deepEqual(sent, ["prewarm"]);
  });
});
