#!/usr/bin/env node
// SPDX-License-Identifier: MIT
/**
 * Open-stage timings in real Chromium: when does a user see the first slide/page/cells, when is the whole file
 * loaded, when can they type? Mounts the shipped custom element (perf/stages/host.html) the way an app does,
 * cold cache, and records ms since navigation for: loader ready, element defined, load start, first paint
 * (`nitro-ready`), chrome (ribbon) in the DOM, everything loaded (`nitro-load`) and editable
 * (`nitro-parse-complete`). It also counts the JS files fetched before first paint.
 *
 * Run it with and without `--latency`: a localhost server hides the cost of each JS file fetched one after
 * another, which is what an app served over a real network pays.
 *
 *   node perf/stages/run.mjs [--latency 0,40] [--runs 5] [--fixtures pptx-S,docx-S,xlsx-S] [--ro]
 *                            [--preload] [--chrome path] [--json out.json] [--md out.md]
 */
import { chromium } from "playwright-core";
import { readFileSync, writeFileSync, existsSync } from "node:fs";
import { join } from "node:path";
import { startServer, REPO } from "../server.mjs";

const argv = process.argv.slice(2);
const arg = (k, d) => { const i = argv.indexOf("--" + k); return i < 0 ? d : argv[i + 1]; };
const flag = (k) => argv.includes("--" + k);
const latencies = String(arg("latency", "0,40")).split(",").map(Number);
const runs = Number(arg("runs", 5));
const ro = flag("ro");
const preload = flag("preload");
// `--loader loader-base`: time another copy of the loader under packages/nitro-xml/ (scripts/ci/stages.sh puts main's there).
const loaders = String(arg("loader", "loader")).split(",");
const corpus = JSON.parse(readFileSync(join(REPO, "perf/fixtures.json"), "utf8")).fixtures;
const want = String(arg("fixtures", "pptx-S,pptx-M,docx-S,docx-M,xlsx-S,xlsx-M")).split(",");
const fixtures = corpus.filter((f) => want.includes(f.id) && existsSync(join(REPO, f.path)));
const STAGES = ["loaderReady", "defined", "loadstart", "firstPaint", "chrome", "allLoaded", "editable"];

const server = await startServer({ cache: "no-store" });
const browser = await chromium.launch({
  headless: true,
  ...(arg("chrome") ? { executablePath: arg("chrome") } : { channel: "chromium" }),
  args: ["--disable-background-timer-throttling", "--disable-renderer-backgrounding", "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1"],
});
const med = (a) => { const s = a.filter((x) => typeof x === "number").sort((x, y) => x - y); return s.length ? s[s.length >> 1] : null; };
const out = [];
for (const loader of loaders) {
for (const lat of latencies) {
  for (const f of fixtures) {
    const samples = [];
    for (let r = 0; r < runs; r++) {
      const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 }, deviceScaleFactor: 1, serviceWorkers: "block" });
      const page = await ctx.newPage();
      const cdp = await ctx.newCDPSession(page);
      await cdp.send("Network.enable");
      await cdp.send("Network.setCacheDisabled", { cacheDisabled: true });
      // Latency per request, ample bandwidth: isolates the round-trip cost from download size.
      if (lat > 0) await cdp.send("Network.emulateNetworkConditions", { offline: false, latency: lat, downloadThroughput: 12.5e6, uploadThroughput: 2.5e6 });
      const q = new URLSearchParams({ fmt: f.format, src: "/" + f.path, ro: ro ? "1" : "0" });
      if (preload) q.set("preload", "1");
      q.set("loader", loader);
      await page.goto(`${server.origin}/perf/stages/host.html?${q}`);
      const want = ro ? "allLoaded" : "editable";
      await page.waitForFunction((k) => window.__marks && (window.__marks[k] != null || window.__marks.error), want, { timeout: 30000 }).catch(() => {});
      await page.waitForTimeout(50);
      const res = await page.evaluate(() => {
        const m = window.__marks;
        const js = performance.getEntriesByType("resource").filter((e) => /\.js(\?|$)/.test(e.name));
        m.jsBeforePaint = js.filter((e) => m.firstPaint == null || e.startTime < m.firstPaint).length;
        m.jsTotal = js.length;
        return m;
      });
      samples.push(res);
      await ctx.close();
    }
    const row = { loader, fixture: f.id, latency: lat, readonly: ro, preload, runs, error: samples.find((s) => s.error)?.error || null };
    for (const k of [...STAGES, "jsBeforePaint", "jsTotal"]) row[k] = med(samples.map((s) => s[k]));
    out.push(row);
    console.log(JSON.stringify(row));
  }
}
}
await browser.close();
await server.close();
const f0 = (x) => (x == null ? "-" : Math.round(x));
const md = [
  `| loader | fixture | RTT ms | loader JS | defined | first paint | chrome | all loaded | editable | JS files before paint / total |`,
  `|---|---|--:|--:|--:|--:|--:|--:|--:|--:|`,
  ...out.map((r) => `| ${r.loader} | ${r.fixture}${r.error ? " (error)" : ""} | ${r.latency} | ${f0(r.loaderReady)} | ${f0(r.defined)} | **${f0(r.firstPaint)}** | ${f0(r.chrome)} | ${f0(r.allLoaded)} | ${f0(r.editable)} | ${f0(r.jsBeforePaint)} / ${f0(r.jsTotal)} |`),
].join("\n");
console.log("\nms since navigation, median of " + runs + (ro ? " (read-only)" : " (editable)") + (preload ? ", preload()" : "") + "\n" + md);
if (arg("json")) writeFileSync(arg("json"), JSON.stringify(out, null, 2) + "\n");
if (arg("md")) writeFileSync(arg("md"), md + "\n");
process.exit(0);
