#!/usr/bin/env node
// SPDX-License-Identifier: MIT
/**
 * Report-only TS vs WASM save latency (#552).
 *
 * Per run: open the fixture (untimed), then time only the save call up to the
 * delivered bytes:
 *   - TS:   saveWorkbook(wb,"xlsx") / saveDocx(model) / PptxHandler#save()
 *   - WASM: Handle.saveDocument()
 * Two modes (--edit=0|1, default 1):
 *   edit=1  one minimal edit is applied (untimed) on both engines before saving, so
 *           both must re-serialise: xlsx A1 text, docx first run bold, pptx first shape text.
 *   edit=0  no edit. WASM returns the retained original package, so this measures a
 *           pass-through against a full TS re-serialise and is NOT like-for-like; the
 *           verdict is reported as NOT-COMPARABLE. Ratio + CI use the same unpaired bootstrap as ts-vs-wasm.mjs.
 * Does NOT arm any gate.
 *
 * Usage: node perf/large/save-vs-ts.mjs [--runs=11] [--warmup=2] [--bootstrap=2000]
 *          [--format=xlsx,docx,pptx] [--tier=S,M] [--json]
 */
import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { performance } from "node:perf_hooks";
import { fileURLToPath, pathToFileURL } from "node:url";
import {
  FIXTURES,
  bootstrapRatioCi,
  gitSha,
  median,
  verdict,
} from "./stats.mjs";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "../..");
const PKG = join(ROOT, "packages/nitro-xml/pkg/nitro_xml_wasm.js");
const WASM = join(ROOT, "packages/nitro-xml/pkg/nitro_xml_wasm_bg.wasm");
const UP = process.env.NITRO_UPSTREAM_DIST ?? join(ROOT, "upstream/src/core/dist");

const args = Object.fromEntries(
  process.argv.slice(2).map((a) => {
    const [k, v] = a.replace(/^--/, "").split("=");
    return [k, v ?? "true"];
  }),
);
const RUNS = Number(args.runs ?? 11);
const WARMUP = Number(args.warmup ?? 2);
const BOOTSTRAP = Number(args.bootstrap ?? 2000);
const EDIT = (args.edit ?? "1") !== "0";
const SEED = Number(args.seed ?? 20261019);
const FORMAT_FILTER = args.format ? args.format.split(",") : null;
const TIER_FILTER = args.tier ? args.tier.split(",") : null;

if (RUNS < 5) throw new Error("save-vs-ts: --runs must be >= 5");

const up = (p) => import(pathToFileURL(join(UP, p)).href);

/** Each opener returns { save }: open is untimed, save is the timed span. */
async function tsEngines() {
  const { loadWorkbook, saveWorkbook } = await up("xlsx/load/index.mjs");
  const { createEditSession } = await up("xlsx/index.mjs");
  const { loadDocument } = await up("docx/load/index.mjs");
  const { PptxHandler } = await up("pptx/index.mjs");
  return {
    xlsx: async (bytes) => {
      const wb = await loadWorkbook(bytes);
      if (!EDIT) return () => saveWorkbook(wb, "xlsx");
      const session = createEditSession(wb, { recalc: false });
      session.setCellInput(0, 0, 0, "save-bench");
      return () => saveWorkbook(session.workbook, "xlsx");
    },
    docx: async (bytes) => {
      const loaded = await loadDocument(bytes);
      if (EDIT) {
        const para = loaded.model.blocks.find((b) => b.type === "paragraph" && b.runs?.length);
        if (!para) throw new Error("docx fixture has no paragraph run to edit");
        para.runs[0].bold = true;
      }
      return () => loaded.save();
    },
    pptx: async (bytes) => {
      const h = new PptxHandler();
      const data = await h.load(bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength));
      if (EDIT) {
        const shape = data.slides[0].elements.find((e) => typeof e.text === "string");
        if (!shape) throw new Error("pptx fixture has no text shape to edit");
        shape.text = "save-bench";
        shape.textSegments = [{ ...(shape.textSegments?.[0] ?? {}), text: "save-bench" }];
      }
      return () => h.save(data.slides);
    },
  };
}

function wasmEdit(name) {
  if (name.endsWith(".xlsx")) {
    return { command: "setCellInput", sheet: 0, row: 0, col: 0, text: "save-bench" };
  }
  if (name.endsWith(".docx")) {
    return { command: "setRunFormatting", blockIndex: 0, runIndex: 0, bold: true };
  }
  return { command: "setShapeText", slideIndex: 0, elementIndex: 0, text: "save-bench" };
}

async function wasmEngine() {
  if (!existsSync(PKG) || !existsSync(WASM)) {
    throw new Error(`missing wasm pkg at ${PKG}; run bash scripts/build-wasm.sh`);
  }
  const { initSync, Handle } = await import(pathToFileURL(PKG).href);
  initSync({ module: readFileSync(WASM) });
  return async (bytes, name) => {
    const h = new Handle(new Uint8Array(bytes));
    h.openDocument(name);
    if (EDIT) {
      h.loadEditorChrome();
      h.setReadOnly(false);
      h.applyEdit(JSON.stringify(wasmEdit(name)));
    }
    return { save: () => h.saveDocument(), free: () => h.free() };
  };
}

async function timeSave(open, runs, warmup) {
  const samples = [];
  const gc = typeof globalThis.gc === "function" ? globalThis.gc : null;
  for (let i = 0; i < warmup + runs; i++) {
    const opened = await open();
    const save = typeof opened === "function" ? opened : opened.save;
    if (gc) gc();
    const t0 = performance.now();
    const out = await save();
    const elapsed = performance.now() - t0;
    if (!out || out.byteLength === 0) throw new Error("save returned no bytes");
    if (opened.free) opened.free();
    if (i >= warmup) samples.push(elapsed);
  }
  return samples;
}

async function main() {
  const sha = gitSha(ROOT);
  const ts = await tsEngines();
  const wasm = await wasmEngine();
  const rows = [];
  const selected = FIXTURES.filter(
    (f) =>
      (!FORMAT_FILTER || FORMAT_FILTER.includes(f.format)) &&
      (!TIER_FILTER || TIER_FILTER.includes(f.tier)),
  );
  for (const f of selected) {
    const path = join(ROOT, f.rel);
    if (!existsSync(path)) {
      throw new Error(`missing fixture ${f.rel}; generate with fixtures/gen/generate.py`);
    }
    const file = readFileSync(path);
    const name = path.split("/").pop();
    console.error(`timing save ${f.format} ${f.tier} (${file.byteLength} B) …`);
    const tsSamples = await timeSave(
      () => ts[f.format](new Uint8Array(file)),
      RUNS,
      WARMUP,
    );
    if (typeof globalThis.gc === "function") globalThis.gc();
    const wasmSamples = await timeSave(() => wasm(file, name), RUNS, WARMUP);
    const ratio = median(wasmSamples) / median(tsSamples);
    const ci = bootstrapRatioCi(wasmSamples, tsSamples, BOOTSTRAP, SEED + rows.length * 97);
    rows.push({
      format: f.format,
      tier: f.tier,
      fixture: f.rel,
      file_bytes: file.byteLength,
      metric: "save_ms",
      ts_entry: { xlsx: "saveWorkbook", docx: "loadDocument().save", pptx: "PptxHandler#save" }[f.format],
      wasm_entry: "Handle.saveDocument",
      runs: RUNS,
      warmup: WARMUP,
      ts_ms_median: median(tsSamples),
      ts_ms_samples: tsSamples.map((x) => +x.toFixed(3)),
      wasm_ms_median: median(wasmSamples),
      wasm_ms_samples: wasmSamples.map((x) => +x.toFixed(3)),
      wasm_over_ts_median: ratio,
      wasm_over_ts_ci95: { lo: ci.lo, hi: ci.hi, bootstrap: ci.B },
      edit: EDIT,
      verdict: EDIT ? verdict(ratio, ci) : "NOT-COMPARABLE",
    });
  }
  const report = {
    schema: 1,
    race: "save-latency-wasm-vs-ts",
    sha,
    when: new Date().toISOString(),
    host: `${process.platform} ${process.arch} node ${process.version}`,
    method: {
      warmupRuns: WARMUP,
      timedRuns: RUNS,
      bootstrap: BOOTSTRAP,
      seed: SEED,
      timer: "performance.now() around the save call only; open is untimed",
      edit: EDIT
        ? "one minimal edit per engine before the timed save (xlsx A1, docx run bold, pptx shape text)"
        : "none; WASM returns retained original bytes, so not like-for-like",
      ratio: "median(wasm)/median(ts); 95% CI via unpaired bootstrap",
    },
    rows,
  };
  process.stdout.write(JSON.stringify(report, null, 2) + "\n");
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
