#!/usr/bin/env node
// SPDX-License-Identifier: MIT
/**
 * First-paint harness for large workbooks (#733). Internal numbers only; never CI-gated.
 *
 *   node perf/large/range-first-paint.mjs <fixture.xlsx> [--runs=10] [--mode=http|file|both]
 *        [--rtt-ms=0] [--kbps=0] [--port=4560] [--bootstrap=2000] [--seed=20261201]
 *
 * http: Chromium (Playwright) over the Range-capable local server (range-server.mjs): time from
 *   `loadUrl()` call to first grid paint (`nitro-ready` when the loader emits it, else the first
 *   `.xg-root` in the shadow DOM), bytes received for the fixture before that paint (CDP), peak
 *   main-thread JS heap (sampled) and main-thread WASM linear memory at paint.
 * file: Node reads the fixture from a local path; time from read start to the first
 *   `prepareFrame()` after `openDocument`, bytes read, JS heap and WASM memory.
 * Prints medians + 95% percentile-bootstrap CIs; JSON on stdout (progress on stderr).
 * Requires `bash scripts/build-wasm.sh` and `cd perf && npm ci`.
 */
import { readFileSync, statSync } from "node:fs";
import { dirname, join, resolve, basename } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { performance } from "node:perf_hooks";
import { startRangeServer } from "./range-server.mjs";
import { median, bootstrapCI } from "../stats.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, "../..");
const PKG_ROOT = join(ROOT, "packages/nitro-xml");
const args = Object.fromEntries(
  process.argv.slice(2).map((a) => {
    const [k, v] = a.replace(/^--/, "").split("=");
    return [k, v ?? "true"];
  }),
);
const positional = process.argv.slice(2).filter((a) => !a.startsWith("--"));
const fixture = positional[0];
if (!fixture) {
  console.error("usage: node perf/large/range-first-paint.mjs <fixture.xlsx> [--runs=10] [--mode=http|file|both] [--rtt-ms=0] [--kbps=0]");
  process.exit(2);
}
const RUNS = Number(args.runs ?? 10);
const MODE = args.mode ?? "both";
if (!["http", "file", "both"].includes(MODE)) throw new Error(`--mode must be http|file|both (got ${MODE})`);
const RTT = Number(args["rtt-ms"] ?? 0);
const KBPS = Number(args.kbps ?? 0);
const BOOT = Number(args.bootstrap ?? 2000);
const SEED = Number(args.seed ?? 20261201);
const fixturePath = resolve(fixture);
const fixtureBytes = statSync(fixturePath).size;
const log = (m) => console.error(m);

function summarize(xs) {
  const [lo, hi] = bootstrapCI(xs, median, { iterations: BOOT, seed: SEED });
  return { median: median(xs), ci95: [lo, hi], n: xs.length, samples: xs };
}

async function runHttp() {
  const { chromium } = await import("playwright-core");
  const srv = await startRangeServer({
    root: PKG_ROOT,
    port: Number(args.port ?? 4560),
    rttMs: RTT,
    kbps: KBPS,
    files: {
      "/first-paint.html": join(HERE, "first-paint-page.html"),
      "/fixture.xlsx": fixturePath,
    },
    headers: { "cross-origin-opener-policy": "same-origin", "cross-origin-embedder-policy": "require-corp" },
  });
  const browser = await chromium.launch(args["chromium-path"] ? { executablePath: args["chromium-path"] } : {});
  const out = { ms: [], bytes: [], peakJsHeap: [], wasmBytes: [], signal: new Set() };
  try {
    for (let i = 0; i < RUNS; i++) {
      const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 } });
      const page = await ctx.newPage();
      const cdp = await ctx.newCDPSession(page);
      await cdp.send("Network.enable");
      await cdp.send("Runtime.enable");
      await cdp.send("Network.setCacheDisabled", { cacheDisabled: true });
      const reqs = new Map();
      let fixtureBytesRecv = 0;
      cdp.on("Network.requestWillBeSent", (e) => {
        if (new URL(e.request.url).pathname === "/fixture.xlsx") reqs.set(e.requestId, true);
      });
      cdp.on("Network.dataReceived", (e) => {
        if (reqs.has(e.requestId)) fixtureBytesRecv += e.dataLength;
      });
      let peak = 0;
      const sampleHeap = async () => {
        const h = await cdp.send("Runtime.getHeapUsage");
        peak = Math.max(peak, h.usedSize);
      };
      let snap = null;
      await page.exposeBinding("__nitroPaint", async () => {
        snap = { bytes: fixtureBytesRecv };
        await sampleHeap();
      });
      let sampleErr = null;
      const timer = setInterval(() => sampleHeap().catch((e) => { sampleErr ??= e; }), 25);
      try {
        await page.goto(`${srv.origin}/first-paint.html?src=${encodeURIComponent("/fixture.xlsx")}`);
        await page.waitForFunction(() => window.__fp && window.__fp.ms !== null, null, { timeout: 120000 });
      } finally {
        clearInterval(timer);
      }
      if (sampleErr) throw sampleErr;
      const fp = await page.evaluate(() => window.__fp);
      await ctx.close();
      if (fp.error) throw Object.assign(new Error(`first paint failed: ${fp.error}`), { code: "first_paint_failed" });
      if (!snap) throw Object.assign(new Error("paint binding never fired"), { code: "first_paint_failed" });
      out.ms.push(fp.ms);
      out.bytes.push(snap.bytes);
      out.peakJsHeap.push(peak);
      out.wasmBytes.push(fp.wasmBytes);
      out.signal.add(fp.signal);
      log(`http run ${i + 1}/${RUNS}: ${fp.ms.toFixed(1)} ms, ${snap.bytes} B, via ${fp.signal}`);
    }
  } finally {
    await browser.close();
    await srv.close();
  }
  return {
    transport: "http-range-server",
    rtt_ms: RTT,
    kbps: KBPS,
    paint_signal: [...out.signal],
    first_paint_ms: summarize(out.ms),
    bytes_before_first_paint: summarize(out.bytes),
    peak_js_heap_bytes: summarize(out.peakJsHeap),
    wasm_memory_bytes_main_thread: summarize(out.wasmBytes),
  };
}

async function runFile() {
  const mod = await import(pathToFileURL(join(PKG_ROOT, "pkg/nitro_xml_wasm.js")).href);
  const exports = mod.initSync({ module: readFileSync(join(PKG_ROOT, "pkg/nitro_xml_wasm_bg.wasm")) });
  const name = basename(fixturePath);
  const out = { ms: [], bytes: [], peakJsHeap: [], wasmBytes: [] };
  for (let i = 0; i < RUNS; i++) {
    globalThis.gc?.();
    const t0 = performance.now();
    const buf = readFileSync(fixturePath);
    const h = new mod.Handle(new Uint8Array(buf));
    h.openDocument(name);
    h.prepareFrame();
    const ms = performance.now() - t0;
    out.ms.push(ms);
    out.bytes.push(buf.length);
    out.peakJsHeap.push(process.memoryUsage().heapUsed);
    out.wasmBytes.push(exports.memory.buffer.byteLength);
    h.free();
    log(`file run ${i + 1}/${RUNS}: ${ms.toFixed(1)} ms`);
  }
  return {
    transport: "node-local-path",
    paint_signal: ["first prepareFrame() after openDocument"],
    first_paint_ms: summarize(out.ms),
    bytes_before_first_paint: summarize(out.bytes),
    peak_js_heap_bytes: summarize(out.peakJsHeap),
    wasm_memory_bytes: summarize(out.wasmBytes),
  };
}

const result = { fixture: fixture, fixture_bytes: fixtureBytes, runs: RUNS, bootstrap: { iterations: BOOT, seed: SEED, level: 0.95 } };
if (MODE !== "file") result.http = await runHttp();
if (MODE !== "http") result.file = await runFile();
console.log(JSON.stringify(result, null, 2));
const fmt = (s, u = "") => `${s.median.toFixed(1)}${u} [${s.ci95[0].toFixed(1)}, ${s.ci95[1].toFixed(1)}]`;
for (const k of ["http", "file"]) {
  if (!result[k]) continue;
  const r = result[k];
  log(`${r.transport}: first paint ${fmt(r.first_paint_ms, " ms")}; bytes ${fmt(r.bytes_before_first_paint)}; heap ${fmt({ median: r.peak_js_heap_bytes.median / 1048576, ci95: r.peak_js_heap_bytes.ci95.map((x) => x / 1048576) }, " MiB")}`);
}
