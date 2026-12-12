// SPDX-License-Identifier: MIT
// Shared stats + fixture table for perf/large/*.mjs (same bootstrap as ts-vs-wasm.mjs).
import { execFileSync } from "node:child_process";

export const FIXTURES = [
  { format: "xlsx", tier: "S", rel: "fixtures/generated/xlsx/cells_1k.xlsx" },
  { format: "xlsx", tier: "M", rel: "fixtures/generated/xlsx/cells_100k.xlsx" },
  { format: "xlsx", tier: "L", rel: "fixtures/generated/xlsx/cells_1m.xlsx" },
  { format: "xlsx", tier: "XL", rel: "fixtures/generated/xlsx/xl_a.xlsx" },
  { format: "docx", tier: "S", rel: "fixtures/generated/docx/pages_10.docx" },
  { format: "docx", tier: "M", rel: "fixtures/generated/docx/pages_100.docx" },
  { format: "docx", tier: "L", rel: "fixtures/generated/docx/pages_500.docx" },
  { format: "docx", tier: "XL", rel: "fixtures/generated/docx/xl_a.docx" },
  { format: "pptx", tier: "S", rel: "fixtures/generated/pptx/slides_10.pptx" },
  { format: "pptx", tier: "M", rel: "fixtures/generated/pptx/slides_50.pptx" },
  { format: "pptx", tier: "L", rel: "fixtures/generated/pptx/slides_200.pptx" },
  { format: "pptx", tier: "XL", rel: "fixtures/generated/pptx/xl_a.pptx" },
];

export function median(xs) {
  if (!xs.length) return NaN;
  const a = [...xs].sort((x, y) => x - y);
  const m = Math.floor(a.length / 2);
  return a.length % 2 ? a[m] : (a[m - 1] + a[m]) / 2;
}

export function percentile(xs, p) {
  if (!xs.length) return NaN;
  const a = [...xs].sort((x, y) => x - y);
  const i = (a.length - 1) * p;
  const lo = Math.floor(i);
  const hi = Math.ceil(i);
  if (lo === hi) return a[lo];
  return a[lo] * (hi - i) + a[hi] * (i - lo);
}

/** Mulberry32 — deterministic bootstrap draws. */
function rng(seed) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/** 95% bootstrap CI of median(wasm)/median(ts); unpaired. */
export function bootstrapRatioCi(wasmSamples, tsSamples, B, seed) {
  const rand = rng(seed);
  const ratios = new Array(B);
  for (let b = 0; b < B; b++) {
    const w = wasmSamples.map(() => wasmSamples[Math.floor(rand() * wasmSamples.length)]);
    const t = tsSamples.map(() => tsSamples[Math.floor(rand() * tsSamples.length)]);
    const tm = median(t);
    ratios[b] = tm > 0 ? median(w) / tm : NaN;
  }
  const finite = ratios.filter((x) => Number.isFinite(x));
  return { lo: percentile(finite, 0.025), hi: percentile(finite, 0.975), B: finite.length };
}

export function verdict(ratioMed, ci) {
  if (ratioMed < 1 && ci.hi < 1) return "WIN";
  if (ratioMed > 1 || ci.lo > 1) return "LOSS";
  return "TIE/LOSS";
}

export function gitSha(root) {
  return execFileSync("git", ["rev-parse", "HEAD"], { cwd: root, encoding: "utf8" }).trim();
}
