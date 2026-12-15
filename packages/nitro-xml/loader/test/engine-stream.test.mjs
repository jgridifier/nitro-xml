// SPDX-License-Identifier: MIT
// The page starts the engine download while the document worker is still loading its own scripts, and streams
// the bytes into the worker (#1399). Check both ends: the worker compiles a streamed engine, a broken stream falls
// back to the worker's own fetch, and the page only downloads when the stream reached the worker.
import { describe, it, afterEach } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { compile } from "../lazy/wasm-cache.js";

const wasmBytes = () => new Uint8Array([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]);
const streamOf = (...chunks) =>
  new ReadableStream({
    start(c) {
      for (const ch of chunks) c.enqueue(ch);
      c.close();
    },
  });

describe("streamed engine in the worker", () => {
  it("compiles the bytes the page streamed in", async () => {
    const b = wasmBytes();
    const mod = await compile(streamOf(b.slice(0, 3), b.slice(3)), null);
    assert.ok(mod instanceof WebAssembly.Module);
  });

  it("falls back to the worker's own fetch when the download broke", async () => {
    const broken = new ReadableStream({
      start(c) {
        c.error(new Error("network"));
      },
    });
    assert.equal(await compile(broken, null), null);
    assert.equal(await compile(streamOf(new Uint8Array([1, 2, 3])), null), null);
  });

  it("keeps a module that is already compiled", async () => {
    const mod = await WebAssembly.compile(wasmBytes());
    assert.equal(await compile(streamOf(new Uint8Array([1])), mod), mod);
  });
});

describe("page-side engine download in prewarmWorker", () => {
  const saved = { Worker: globalThis.Worker, fetch: globalThis.fetch };
  afterEach(() => {
    globalThis.Worker = saved.Worker;
    globalThis.fetch = saved.fetch;
  });

  function fakeWorker(refuseStreams) {
    const posted = [];
    globalThis.Worker = class {
      postMessage(msg, transfer) {
        if (refuseStreams && msg.module) throw new DOMException("not transferable", "DataCloneError");
        posted.push(structuredClone(msg, { transfer: transfer || [] }));
      }
    };
    return posted;
  }

  it("posts the download as the worker's first message, and the worker gets the engine bytes", async () => {
    const posted = fakeWorker(false);
    const fetched = [];
    globalThis.fetch = async (u) => (fetched.push(String(u)), new Response(wasmBytes()));
    const { prewarmWorker } = await import("../bootstrap.js?stream");
    assert.ok(prewarmWorker());
    assert.equal(posted.length, 1);
    assert.equal(posted[0].type, "prewarm");
    assert.ok(posted[0].module instanceof ReadableStream);
    assert.equal(fetched.length, 1);
    assert.match(fetched[0], /nitro_xml_wasm_bg\.wasm$/);
    assert.ok((await compile(posted[0].module, null)) instanceof WebAssembly.Module);
  });

  it("downloads nothing when the browser cannot hand a stream to a worker", async () => {
    const posted = fakeWorker(true);
    let fetched = 0;
    globalThis.fetch = async () => (fetched++, new Response(wasmBytes()));
    const { prewarmWorker } = await import("../bootstrap.js?nostream");
    assert.ok(prewarmWorker());
    assert.deepEqual(posted, [{ type: "prewarm" }]);
    assert.equal(fetched, 0);
  });

  it("the worker hands the posted download to the compile before initCore", () => {
    const src = readFileSync(new URL("../worker.js", import.meta.url), "utf8");
    assert.ok(src.indexOf("compileWasmModule(msg.module)") < src.indexOf("await initCore();"));
  });
});
