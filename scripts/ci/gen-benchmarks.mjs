#!/usr/bin/env node
// SPDX-License-Identifier: MIT
// Generates /benchmarks/index.html for GitHub Pages from perf/history.jsonl.
// Usage: node scripts/ci/gen-benchmarks.mjs <history.jsonl> <out.html> [site-dir] [failure-provenance.json]
//   site-dir  assembled Pages dir (reads demo/nitro-xml/{pkg,loader} for the bundle section)
//   failure-provenance.json  defaults to perf/baselines/failure-provenance.json (timeouts are kept, #495)
// Called by scripts/ci/pages.sh. No npm dependencies; Node builtins only.
//
// Design rules (from #495):
//  - Headline cells claim nothing until same-host WASM+TS rows exist; wins never use the word "faster"
//  - Losses must be listed before wins when both exist
//  - Method section discloses host, Chrome version and memory measurement approach
//  - No provisional numbers; measured-only table
//  - No npm install link (package not yet published)

import { readFileSync, writeFileSync, mkdirSync, existsSync, readdirSync } from 'node:fs';
import { brotliCompressSync, constants as zc } from 'node:zlib';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const repoRoot = join(dirname(fileURLToPath(import.meta.url)), '..', '..');
const [,, histFile, outFile, siteDir, provArg] = process.argv;
if (!histFile || !outFile) {
  process.stderr.write('usage: gen-benchmarks.mjs <history.jsonl> <out.html> [site-dir] [failure-provenance.json]\n');
  process.exit(1);
}

const rows = readFileSync(histFile, 'utf8')
  .split('\n').filter(Boolean).map(l => JSON.parse(l));

const hasWasm = rows.some(r => r.engine === 'wasm');
const latestRow = rows.reduce((b, r) => (!b || r.date > b.date) ? r : b, null);
const latestCommit = (latestRow?.commit ?? '').slice(0, 7);
const latestDate = (latestRow?.date ?? '').slice(0, 10);
const generatedAt = new Date().toISOString();

// --- Host / comparability ---
// Two rows are comparable only when measured on the same host id with the same Chrome build.
const hostId = r => r?.host?.id ?? r?.runner ?? 'unknown';
const chromeOf = r => r?.chrome_version ?? r?.host?.chrome_version ?? 'unknown';
const sameConditions = (a, b) => hostId(a) === hostId(b) && chromeOf(a) === chromeOf(b);
const hostLabel = r => r ? `${hostId(r)} (${r.host?.cpu ?? 'cpu unknown'}, ${r.host?.cores ?? '?'} cores, Chrome ${chromeOf(r)})` : 'unknown';
const hostsSeen = new Map();
for (const r of rows) if (!hostsSeen.has(hostId(r))) hostsSeen.set(hostId(r), r);

const latestOf = list => list.reduce((b, r) => (!b || r.date > b.date) ? r : b, null);
const pick = (fid, engine, mode, cpu, pred = () => true) =>
  latestOf(rows.filter(r => r.fixture_id === fid && r.engine === engine && r.mode === mode && (r.cpu_throttle ?? 1) === cpu && pred(r)));
const mv = (r, key) => r?.metrics?.[key]?.median ?? null;
const mmin = (r, key) => r?.metrics?.[key]?.min ?? null;
const mmax = (r, key) => r?.metrics?.[key]?.max ?? null;
const heapKey = r => r?.metrics?.peak_heap_used_bytes ? 'peak_heap_used_bytes' : 'JSHeapUsedSize';

// One head-to-head per fixture at a single CPU throttle (default cold, 1x).
// Never mixes hosts, Chrome builds, fixture bytes, or throttle levels.
function compare(fid, metric, cpu = 1) {
  const w = pick(fid, 'wasm', 'cold', cpu);
  const tsAny = pick(fid, 'ts', 'cold', cpu);
  if (!w) return { fid, cpu, status: 'unmeasured', ts: tsAny, wasm: null };
  const sameBytes = r => !r.fixture_sha256 || !w.fixture_sha256 || r.fixture_sha256 === w.fixture_sha256;
  const ts = pick(fid, 'ts', 'cold', cpu, r => sameConditions(r, w) && sameBytes(r));
  if (!ts) {
    const mismatch = tsAny && w && tsAny.fixture_sha256 && w.fixture_sha256 && tsAny.fixture_sha256 !== w.fixture_sha256;
    return { fid, cpu, status: mismatch ? 'mismatch' : (tsAny ? 'cross-host' : 'unmeasured'), ts: tsAny, wasm: w };
  }
  const key = metric ?? 'first_paint_ms';
  const k = key === 'heap' ? heapKey(ts) : key;
  const [tm, wm] = [mv(ts, k), mv(w, k)];
  if (tm == null || wm == null || tm <= 0) return { fid, cpu, status: 'unmeasured', ts, wasm: w };
  const ratio = wm / tm;
  const lo = mmin(w, k) / mmax(ts, k), hi = mmax(w, k) / mmin(ts, k);
  const status = ratio > 1 ? 'loss' : (Number.isFinite(hi) && hi < 1 ? 'win' : 'tie');
  return { fid, cpu, status, ts, wasm: w, ratio, lo, hi, tsVal: tm, wasmVal: wm, metricKey: k };
}
const ORDER = { loss: 0, tie: 1, win: 2, 'cross-host': 3, unmeasured: 4 };
const byLossFirst = (a, b) => (ORDER[a.status] - ORDER[b.status]) || ((b.ratio ?? 0) - (a.ratio ?? 0)) || a.fid.localeCompare(b.fid);

// --- Fixtures ---
const FORMATS = ['xlsx', 'docx', 'pptx'];
const FORMAT_LABEL = { xlsx: 'Excel (.xlsx)', docx: 'Word (.docx)', pptx: 'PowerPoint (.pptx)' };
const TIERS = ['S', 'M', 'L', 'XL'];
const fmtOf = fid => FORMATS.find(f => fid.includes(`${f}-`)) ?? null;
const allFixtures = [...new Set(rows.map(r => r.fixture_id))].filter(fmtOf);
const canonical = (fmt, tier) => `${fmt}-${tier}`;

// --- HTML helpers ---
const h = s => String(s ?? '').replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
const NA = '<span class="na">not yet measured</span>';
const fmtMs = v => v == null ? NA : `${v >= 100 ? Math.round(v).toLocaleString('en-US') : v.toFixed(1)} ms`;
const fmtMiB = v => v == null ? NA : `${(v / 1_048_576).toFixed(1)} MiB`;
// Show the recorded n always. A 95% CI is shown only when the row recorded one (n>=10); never invent or pad it.
function fmtMeasured(row, key, fmtFn) {
  const v = mv(row, key);
  if (row == null || v == null) return NA;
  const n = row.n;
  const ci = (n >= 10 && Array.isArray(row.metrics?.[key]?.median_ci95)) ? row.metrics[key].median_ci95 : null;
  const bits = [];
  if (n != null) bits.push(`n=${n}`);
  if (ci) bits.push(`95% CI ${fmtFn(ci[0])}–${fmtFn(ci[1])}`);
  const note = bits.length ? ` <span class="muted">(${bits.join(', ')})</span>` : '';
  return `${fmtFn(v)}${note}`;
}
const cpuLabel = cpu => `${cpu}× CPU`;
const runLink = r => {
  if (!r) return '';
  const id = String(r.ci_job ?? '').replace(/[^0-9]/g, '');
  return id ? `<a href="https://github.com/jgridifier/nitro-xml/actions/runs/${id}">CI run ${id}</a>` : `<span class="muted">${h(r.runner ?? 'local')} run, ${h((r.date ?? '').slice(0, 10))}</span>`;
};
const verdictCell = c => {
  switch (c.status) {
    case 'loss': return `<td class="loss"><span aria-hidden="true">▼</span> WASM ${c.ratio.toFixed(2)}× the TS time (loss)</td>`;
    case 'tie': return `<td class="tie"><span aria-hidden="true">●</span> ratio ${c.ratio.toFixed(2)}, min–max range spans 1.0 (not a win)</td>`;
    case 'win': return `<td class="win"><span aria-hidden="true">▲</span> ratio ${c.ratio.toFixed(2)}, range ${c.lo.toFixed(2)}–${c.hi.toFixed(2)}</td>`;
    case 'cross-host': return '<td class="xhost">not comparable: TS and WASM measured on different hosts</td>';
    case 'mismatch': return '<td class="xhost">not comparable: TS and WASM used different fixture bytes</td>';
    default: return '<td class="na">not yet measured</td>';
  }
};

// Sections of results: one table per format and CPU throttle, losses first.
// A table at 1× never contains 4× numbers, and vice versa; L at 4× is always emitted as "not yet measured".
function resultsTable(fmt, metric, cpu = 1) {
  const mem = metric === 'heap';
  const fixtures = new Set(allFixtures.filter(f => fmtOf(f) === fmt));
  if (cpu === 4) fixtures.add(canonical(fmt, 'L'));
  const cmp = [...fixtures].map(fid => compare(fid, metric, cpu)).filter(c => cpu === 4 || c.ts || c.wasm);
  if (!cmp.length) return '<p class="na-block">No data yet for this format.</p>';
  cmp.sort(byLossFirst);
  const body = cmp.map(c => {
    const tsKey = mem ? heapKey(c.ts) : 'first_paint_ms';
    const wasmKey = mem ? heapKey(c.wasm) : 'first_paint_ms';
    const isL = (c.fid.split('-').pop() === 'L');
    const label = `${h(c.fid)} <span class="muted">${h(cpuLabel(cpu))}</span>`;
    if (cpu === 4 && isL && c.status === 'unmeasured') {
      return `<tr>
  <td data-label="Fixture">${label}</td>
  <td data-label="TS" class="r num">${NA}</td>
  <td data-label="WASM" class="r num">${NA}</td>
  <td class="na">not yet measured</td>
  <td data-label="Run"></td>
</tr>`;
    }
    return `<tr>
  <td data-label="Fixture">${label}</td>
  <td data-label="TS" class="r num">${fmtMeasured(c.ts, tsKey, mem ? fmtMiB : fmtMs)}</td>
  <td data-label="WASM" class="r num">${fmtMeasured(c.wasm, wasmKey, mem ? fmtMiB : fmtMs)}</td>
  ${verdictCell(c)}
  <td data-label="Run">${runLink(c.wasm ?? c.ts)}</td>
</tr>`;
  }).join('\n');
  return `<div class="scroll"><table class="stack">
<caption>${h(FORMAT_LABEL[fmt])} — ${mem ? 'JS heap after cold parse' : 'first paint, cold load'}, ${h(cpuLabel(cpu))}; median of the recorded n per row; sorted losses first. This table only contains ${h(cpuLabel(cpu))} measurements.</caption>
<thead><tr><th>Fixture</th><th>TS</th><th>WASM</th><th>WASM vs TS</th><th>Source</th></tr></thead>
<tbody>
${body}
</tbody></table></div>`;
}
function resultsBlock(fmt, metric) {
  return `${resultsTable(fmt, metric, 1)}
<h4>${h(FORMAT_LABEL[fmt])} — ${h(cpuLabel(4))}</h4>
<p class="muted">These rows are not compared with the 1× CPU table above. L at 4× CPU has not been recorded.</p>
${resultsTable(fmt, metric, 4)}`;
}

// --- Headline: format × tier grid + chart (canonical S/M/L/XL fixtures only) ---
const headline = FORMATS.flatMap(fmt => TIERS.map(tier => ({ fmt, tier, ...compare(canonical(fmt, tier)) })));
// Stable: within a status, keep xlsx/docx/pptx × S/M/L/XL order.
const headlineRows = [...headline].sort((a, b) => (ORDER[a.status] - ORDER[b.status]) || ((b.ratio ?? 0) - (a.ratio ?? 0)));

function headlineGrid() {
  const cells = headlineRows.map(c => {
    let body;
    if (c.status === 'loss') body = `<strong class="loss">▼ loss</strong><span>WASM ${c.ratio.toFixed(2)}× TS time</span>`;
    else if (c.status === 'tie') body = `<strong class="tie">● no clear win</strong><span>ratio ${c.ratio.toFixed(2)}; range spans 1.0</span>`;
    else if (c.status === 'win') body = `<strong class="win">▲ lower time</strong><span>ratio ${c.ratio.toFixed(2)}</span>`;
    else if (c.status === 'cross-host') body = '<strong class="xhost">not comparable</strong><span>different hosts</span>';
    else body = '<strong class="na">not yet measured</strong><span>no WASM run</span>';
    const cpu = c.tier === 'L' ? `<span class="muted">1× CPU</span>` : '';
    return `<li class="cell ${c.status}"><b>${h(FORMAT_LABEL[c.fmt])} · ${c.tier}</b>${cpu}${body}</li>`;
  }).join('\n');
  return `<ul class="grid">\n${cells}\n</ul>`;
}

function headlineChart() {
  const pts = headlineRows.filter(c => ['loss', 'tie', 'win'].includes(c.status));
  if (!pts.length) {
    return `<div class="chart-placeholder" role="img" aria-label="WASM vs TS chart: not yet measured">
  <span class="na-badge">not yet measured</span>
  <p>No tier has a same-host WASM and TS run in <code>perf/history.jsonl</code> yet. The chart appears
     only from real runs, with losses first; there are no provisional numbers.</p>
</div>`;
  }
  const W = 560, rowH = 30, padL = 150, padR = 24, padT = 8, H = padT + pts.length * rowH + 26;
  const maxR = Math.max(2, ...pts.map(p => p.ratio)) * 1.05;
  const x = r => padL + (r / maxR) * (W - padL - padR);
  const bars = pts.map((p, i) => {
    const y = padT + i * rowH;
    return `<text x="${padL - 8}" y="${y + 19}" text-anchor="end" class="lbl">${h(`${p.fmt} ${p.tier}`)}</text>
<rect x="${padL}" y="${y + 4}" width="${(x(p.ratio) - padL).toFixed(1)}" height="${rowH - 10}" class="bar-${p.status}"/>
<text x="${x(p.ratio) + 5}" y="${y + 19}" class="lbl">${p.ratio.toFixed(2)}</text>`;
  }).join('\n');
  return `<svg viewBox="0 0 ${W} ${H}" role="img" aria-label="WASM/TS first-paint time ratio per format and tier; below 1.0 means WASM took less time">
${bars}
<line x1="${x(1)}" x2="${x(1)}" y1="${padT}" y2="${H - 22}" class="one"/>
<text x="${x(1)}" y="${H - 6}" text-anchor="middle" class="lbl">1.0 = parity</text>
</svg>`;
}

// L at 4× CPU is a separate, uncompared block. Never placed on the 1× chart.
function l4xSection() {
  const cells = FORMATS.map(fmt => `<li class="cell unmeasured"><b>${h(FORMAT_LABEL[fmt])} · L</b><span class="muted">4× CPU</span><strong class="na">not yet measured</strong><span>no 4× CPU run</span></li>`).join('\n');
  return `<h3>L at 4× CPU</h3>
<p>These cells are not compared with the 1× CPU results above, and they are not on the chart.</p>
<ul class="grid">
${cells}
</ul>`;
}

// --- Timeouts / failures (kept, from failure-provenance) ---
const provPath = provArg ?? join(repoRoot, 'perf/baselines/failure-provenance.json');
const prov = existsSync(provPath) ? JSON.parse(readFileSync(provPath, 'utf8')) : null;
function failuresSection() {
  if (!prov?.cells?.length) return '<p class="na-block">No failure record available.</p>';
  const counts = {};
  for (const c of prov.cells) counts[c.status] = (counts[c.status] ?? 0) + 1;
  const desc = prov.statuses ?? {};
  const summary = Object.entries(counts).sort((a, b) => b[1] - a[1])
    .map(([s, n]) => `<li><strong>${n}</strong> ${h(s.replace(/_/g, ' '))} — ${h(desc[s] ?? '')}</li>`).join('\n');
  const timeouts = prov.cells.filter(c => c.status === 'observed_timeout').sort((a, b) => a.fixture.localeCompare(b.fixture));
  const trs = timeouts.map(c => `<tr><td data-label="Fixture">${h(c.fixture)}</td><td data-label="Mode">${h(c.mode)}</td><td data-label="CPU">${c.cpu_throttle}×</td><td data-label="Error">${h(String(c.error ?? '').split('\n')[0])}</td></tr>`).join('\n');
  return `<p>Cells that did not complete on the TS baseline sweep are kept here, not dropped from the record. ${prov.cells.length} cells in total:</p>
<ul>${summary}</ul>
<details><summary>${timeouts.length} observed timeouts (TS baseline)</summary>
<div class="scroll"><table class="stack"><thead><tr><th>Fixture</th><th>Mode</th><th>CPU</th><th>Error</th></tr></thead><tbody>
${trs}
</tbody></table></div></details>`;
}

// --- Bundle size (measured at Pages build time from the shipped artefacts) ---
function bundleSection() {
  const dir = siteDir ? join(siteDir, 'demo/nitro-xml') : null;
  if (!dir || !existsSync(join(dir, 'pkg'))) return `<p class="na-block">${NA} (bundle sizes are measured when the Pages site is assembled).</p>`;
  const br = buf => brotliCompressSync(buf, { params: { [zc.BROTLI_PARAM_QUALITY]: 11 } }).length;
  const kib = n => `${(n / 1024).toFixed(1)} KiB`;
  const wasmFile = readdirSync(join(dir, 'pkg')).find(f => f.endsWith('_bg.wasm'));
  const wasm = readFileSync(join(dir, 'pkg', wasmFile));
  const jsFiles = [];
  const walk = d => { for (const e of readdirSync(d, { withFileTypes: true })) { const p = join(d, e.name); if (e.isDirectory()) { if (e.name !== 'lazy' && e.name !== 'test') walk(p); } else if (e.name.endsWith('.js')) jsFiles.push(p); } };
  walk(join(dir, 'loader'));
  jsFiles.sort();
  const glue = join(dir, 'pkg/nitro_xml_wasm.js');
  const loaderBuf = Buffer.concat([...jsFiles.map(f => Buffer.concat([readFileSync(f), Buffer.from('\n')])), ...(existsSync(glue) ? [readFileSync(glue)] : [])]);
  const budget = JSON.parse(readFileSync(join(repoRoot, 'perf/budgets.json'), 'utf8')).loader_js_brotli_kb;
  return `<div class="scroll"><table><thead><tr><th>Artefact</th><th>Raw</th><th>Brotli (q11)</th><th>Budget</th></tr></thead><tbody>
<tr><td>Eager loader JS (hand-written + wasm-bindgen glue)</td><td class="r num">${kib(loaderBuf.length)}</td><td class="r num">${kib(br(loaderBuf))}</td><td class="r num">≤ ${budget} KiB</td></tr>
<tr><td>WASM engine (<code>${h(wasmFile)}</code>, loaded lazily)</td><td class="r num">${kib(wasm.length)}</td><td class="r num">${kib(br(wasm))}</td><td class="r muted">no ceiling yet</td></tr>
</tbody></table></div>
<p class="muted">The upstream TypeScript bundles are measurement baselines only and are not compared here: no like-for-like bundle comparison has been run.</p>`;
}

const hostsList = [...hostsSeen.values()].map(r => `<li>${h(hostLabel(r))}</li>`).join('\n');
const nextClaim = hasWasm
  ? 'Where a cell shows lower WASM time it is a measurement on the stated host, not a published speed claim; Head of Product signs off any public claim.'
  : 'No WASM run is recorded in the history yet, so every comparison cell is <em>not yet measured</em>.';

const css = `
/* Shared theme: ../assets/site.css (tokens, header, footer, .page typography). Only report-specific rules live here. */
.page .na{color:var(--mut);font-style:italic}
.page .muted{color:var(--mut);font-weight:400}
.page .na-block{color:var(--mut);font-style:italic;padding:1rem 0}
.page .na-badge{display:inline-block;background:var(--sunken);border:1px solid var(--line);color:var(--fg);padding:4px 12px;border-radius:999px;font-weight:600}
.page .chart-placeholder{border:2px dashed var(--line);border-radius:var(--r);padding:1.2rem;margin:1rem 0;text-align:center;color:var(--mut)}
.page svg{width:100%;height:auto;max-width:640px;display:block;margin:.6rem 0}
.page svg .lbl{font:12px var(--font);fill:var(--fg)}
.page svg .one{stroke:var(--fg);stroke-width:1.5;stroke-dasharray:4 3}
.bar-loss{fill:var(--loss)}.bar-win{fill:var(--win)}.bar-tie{fill:var(--tie)}
.page .grid{list-style:none;margin:.6rem 0;padding:0;display:grid;grid-template-columns:repeat(auto-fill,minmax(210px,1fr));gap:.75rem}
.page .cell{background:var(--surface);border:1px solid var(--line);border-left:4px solid var(--line);border-radius:var(--r-sm);padding:.6rem .8rem;display:flex;flex-direction:column;font-size:var(--t-sm)}
.cell.loss{border-left-color:var(--loss)}.cell.win{border-left-color:var(--win)}.cell.tie{border-left-color:var(--tie)}.cell.cross-host{border-left-color:var(--mut)}
.page .cell span{color:var(--mut)}
.page caption{text-align:left;padding:8px 12px;font-size:var(--t-sm);color:var(--mut);background:var(--sunken)}
.page td{vertical-align:middle}
.r{text-align:right}.num{font-variant-numeric:tabular-nums}
.win{color:var(--win);font-weight:600}.loss{color:var(--loss);font-weight:600}.tie{color:var(--tie);font-weight:600}.xhost{color:var(--mut);font-weight:600}
.page dl.method{display:grid;grid-template-columns:max-content 1fr;gap:.5rem 1.25rem;font-size:var(--t-sm)}
.page dl.method dt{font-weight:600;white-space:nowrap}
.page dl.method dd{margin:0}
.page .links{display:flex;flex-wrap:wrap;gap:.5rem 1rem;margin:1rem 0}
.page .links a{display:inline-flex;align-items:center;min-height:40px;background:var(--accent);color:var(--accent-ink);padding:0 18px;border-radius:10px;text-decoration:none;font-weight:600}
.page .links a:hover{filter:brightness(1.08)}
.page details{margin:.6rem 0}
@media(max-width:640px){
  .page dl.method{grid-template-columns:1fr}
  .page dl.method dt{margin-top:.5rem}
  .page .scroll{border:0;background:none}
  .page table.stack{min-width:0}
  table.stack thead{position:absolute;left:-9999px}
  table.stack tr{display:block;border:1px solid var(--line);border-radius:var(--r-sm);background:var(--surface);margin:.5rem 0}
  table.stack td{display:flex;justify-content:space-between;gap:1rem;border-top:1px solid var(--line);text-align:right}
  table.stack td[data-label]::before{content:attr(data-label);font-weight:600;color:var(--fg);text-align:left}
  .page caption{display:block}
}`;

const page = `<!doctype html>
<!-- SPDX-License-Identifier: MIT; generated ${generatedAt} by scripts/ci/gen-benchmarks.mjs -->
<html lang="en"><head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="stylesheet" href="../assets/site.css">
<script src="../assets/site.js"></script>
<title>Nitro XML &mdash; Benchmarks</title>
<meta name="description" content="Benchmarks for Nitro XML, a Rust/WebAssembly Office viewer/editor for Excel, Word and PowerPoint in the browser, against the upstream TypeScript engine: losses first, timeouts kept, method and host disclosed.">
<meta property="og:type" content="website">
<meta property="og:title" content="Nitro XML &mdash; Benchmarks">
<meta property="og:description" content="Measured, reproducible benchmarks: WASM vs TypeScript on Excel, Word and PowerPoint (S/M/L/XL). Losses first, timeouts kept, hosts disclosed.">
<meta property="og:url" content="https://jgridifier.github.io/nitro-xml/benchmarks/">
<meta name="twitter:card" content="summary">
<link rel="canonical" href="https://jgridifier.github.io/nitro-xml/benchmarks/">
<style>${css}
</style>
</head><body class="site">
<a class="skip" href="#main">Skip to content</a>
<header class="site-hd"><div class="wrap">
  <a class="brand" href="../"><svg viewBox="0 0 28 28" aria-hidden="true"><rect width="28" height="28" rx="8" style="fill:var(--accent)"/><path d="M9 20V8l10 12V8" fill="none" style="stroke:var(--accent-ink)" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"/></svg>Nitro XML</a>
  <nav aria-label="Site">
    <a href="../demo/">Demos</a>
    <a href="https://github.com/jgridifier/nitro-xml/tree/main/docs">Docs</a>
    <a href="../benchmarks/" aria-current="page">Benchmarks</a>
    <a href="../plan/">Plan</a>
    <a href="https://github.com/jgridifier/nitro-xml">GitHub</a>
  </nav>
    <button class="theme-btn" type="button" aria-label="Toggle dark theme" title="Toggle light / dark theme" aria-pressed="false"><svg viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2"><circle cx="12" cy="12" r="8"/><path d="M12 4a8 8 0 0 1 0 16z" fill="currentColor"/></svg></button>
</div></header>
<main id="main" class="page">
<h1>Benchmarks</h1>
<p class="lede">Nitro XML against the upstream TypeScript engine on shared fixtures.</p>

<div class="note">
  <strong>Data as of ${h(latestDate)} (commit <code>${h(latestCommit)}</code>).</strong>
  ${nextClaim}
  A comparison appears only when TS and WASM were measured on the same host and Chrome build; otherwise it says <em>not comparable</em>.
  Losses are listed first. Head of Product signs off on public claims.
</div>

<h2>Headline: WASM vs TypeScript by format and tier</h2>
<p>First paint, cold load, 1× CPU, canonical S/M/L/XL fixtures. L rows are labelled 1× CPU. Losses and no-clear-win cells come first. This chart only contains 1× CPU measurements.</p>
${headlineGrid()}
${headlineChart()}
${l4xSection()}

<h2>All results</h2>
<p>Every fixture in the history, losses first within each format. <em>Not yet measured</em> is never replaced by an estimate. 1× CPU and 4× CPU are in separate tables and are not compared with each other.</p>
${FORMATS.map(fmt => `<h3>${h(FORMAT_LABEL[fmt])} &mdash; speed</h3>\n${resultsBlock(fmt)}`).join('\n')}

<h3>Memory</h3>
<p>JS heap after a cold parse. It excludes WASM linear memory, so on its own it flatters WASM; a like-for-like peak-RSS comparison is produced by the <code>perf-beats-ts</code> job, not by this history. 1× CPU and 4× CPU stay in separate tables.</p>
${FORMATS.map(fmt => `<h4>${h(FORMAT_LABEL[fmt])}</h4>\n${resultsBlock(fmt, 'heap')}`).join('\n')}

<h3>Bundle size</h3>
${bundleSection()}

<h2>Timeouts and failures</h2>
${failuresSection()}

<h2>Method</h2>
<dl class="method">
  <dt>Engines</dt>
  <dd>TS: upstream ChristopherVR/ooxml pinned at <code>e66aaec</code> (correctness oracle and baseline). WASM: this repo's Rust engine through the Nitro loader.</dd>
  <dt>Browser</dt>
  <dd>Headless Chromium via Playwright (Chrome ${h(chromeOf(latestRow))} on the latest run), one fresh page per iteration.</dd>
  <dt>Hosts</dt>
  <dd><ul>${hostsList}</ul>Rows from different hosts are never compared with each other.</dd>
  <dt>Fixtures</dt>
  <dd>Canonical tiers S/M/L/XL per format from <code>perf/fixtures.json</code>, plus the generated and real-world corpus in <code>perf/history.jsonl</code>.</dd>
  <dt>Runs (n)</dt>
  <dd>Each cell shows the median of the n recorded on that row (never padded). A 95% bootstrap CI of the median is shown only when the row recorded one, which is when n≥10. L is measured at 1× CPU only (cold and warm, same host, same fixture bytes, TS and WASM).</dd>
  <dt>Timing</dt>
  <dd><code>first_paint_ms</code>: navigation start to first painted frame; cold = no cache. Comparisons are only made between rows at the same CPU throttle. L at 4× CPU is <em>not yet measured</em>.</dd>
  <dt>Source</dt>
  <dd><code>perf/history.jsonl</code> and <code>perf/baselines/failure-provenance.json</code>; generated by <code>scripts/ci/gen-benchmarks.mjs</code> via <code>scripts/ci/pages.sh</code> on every Pages build. Reproduce with <code>node perf/run.mjs</code> (see <a href="https://github.com/jgridifier/nitro-xml/blob/main/perf/README.md">perf/README</a>).</dd>
</dl>

<h2>Comparison with other viewers</h2>
<p>Only tools measured on our own harness appear on the <a href="../scoreboard/">scoreboard</a>; races not yet run show <em>not entered</em>.</p>

<h2>Try it</h2>
<div class="links">
  <a href="../demo/">Live demo</a>
  <a href="https://github.com/jgridifier/nitro-xml">Source on GitHub</a>
</div>
<p class="note">The <code>nitro-xml</code> npm package is not yet published; this page will link it once it is.</p>

<p class="gen">Generated ${generatedAt} &middot; <code>scripts/ci/gen-benchmarks.mjs</code> via <code>scripts/ci/pages.sh</code></p>
</main>
<footer class="site-ft"><div class="wrap">
  <span>Nitro XML</span>
  <span data-stamp>Live build</span>
  <span class="grow"></span>
  <a href="https://github.com/jgridifier/nitro-xml/blob/main/LICENSE">MIT licence</a>
  <a href="https://github.com/jgridifier/nitro-xml">Source on GitHub</a>
</div></footer>
</body></html>
`;

mkdirSync(dirname(outFile), { recursive: true });
writeFileSync(outFile, page);
console.log(`gen-benchmarks: wrote ${outFile} (${rows.length} rows, ${hasWasm ? 'WASM data present' : 'no WASM data yet'})`);
