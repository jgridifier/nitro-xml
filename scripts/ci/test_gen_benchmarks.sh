#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Test for scripts/ci/gen-benchmarks.mjs (#495): synthetic history with a WASM loss, a WASM win,
# a cross-host pair and a timeout record. Asserts the honesty rules the public page promises.
set -euo pipefail
cd "$(dirname "$0")/../.."
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT

node - "$T" <<'JS'
const fs = require('fs');
const T = process.argv[2];
const m = (med, spread = 0.02) => ({ median: med, min: med * (1 - spread), max: med * (1 + spread), p95: med });
const hostA = { id: 'host-a', cpu: 'TestCPU', cores: 4, kind: 'ci' };
const hostB = { id: 'host-b', cpu: 'OtherCPU', cores: 8, kind: 'box' };
const row = (fid, engine, host, fp, heap, extra = {}) => ({
  commit: 'abcdef1234', date: '2026-11-10T00:00:00Z', engine, fixture_id: fid, mode: 'cold', cpu_throttle: 1,
  chrome_version: '156.0.1', runner: 'ci', host, n: 10, metrics: { first_paint_ms: m(fp), JSHeapUsedSize: m(heap) }, ...extra,
});
const rows = [
  row('xlsx-S', 'ts', hostA, 100, 1e7), row('xlsx-S', 'wasm', hostA, 150, 2e7, { ci_job: '123456' }),   // loss
  row('docx-S', 'ts', hostA, 100, 1e7), row('docx-S', 'wasm', hostA, 50, 5e6),                           // win
  row('pptx-S', 'ts', hostA, 100, 1e7), row('pptx-S', 'wasm', hostB, 10, 5e6),                           // cross-host
  row('pptx-M', 'ts', hostA, 200, 1e7),                                                                  // ts only
];
fs.writeFileSync(`${T}/h.jsonl`, rows.map(r => JSON.stringify(r)).join('\n') + '\n');
fs.writeFileSync(`${T}/prov.json`, JSON.stringify({ statuses: { observed_timeout: 'harness hit its timeout' },
  cells: [{ fixture: 'gen-docx-xl-a', mode: 'cold', cpu_throttle: 1, status: 'observed_timeout', error: 'Timeout 300000ms exceeded.' }] }));
fs.writeFileSync(`${T}/empty.jsonl`, JSON.stringify(row('xlsx-S', 'ts', hostA, 100, 1e7)) + '\n');
JS

node scripts/ci/gen-benchmarks.mjs "$T/h.jsonl" "$T/out.html" "" "$T/prov.json" >/dev/null
node scripts/ci/gen-benchmarks.mjs "$T/empty.jsonl" "$T/empty.html" "" "$T/prov.json" >/dev/null

fail() { echo "FAIL: $*" >&2; exit 1; }
O="$T/out.html"
grep -q 'WASM 1.50× the TS time (loss)' "$O" || fail "loss not shown"
grep -q 'not comparable: TS and WASM measured on different hosts' "$O" || fail "cross-host not marked"
grep -q 'actions/runs/123456' "$O" || fail "CI run link missing"
grep -q 'gen-docx-xl-a' "$O" || fail "timeout dropped"
grep -q 'og:title' "$O" || fail "OG metadata missing"
! grep -qi 'faster' "$O" || fail "page uses the word 'faster'"
# Losses first: in the xlsx-S/docx-S headline grid the loss precedes the win.
node -e '
const s=require("fs").readFileSync(process.argv[1],"utf8");
const g=s.slice(s.indexOf("<ul class=\"grid\">"), s.indexOf("</ul>", s.indexOf("<ul class=\"grid\">")));
const i=g.indexOf("cell loss"), j=g.indexOf("cell win"), k=g.indexOf("cell cross-host"), l=g.indexOf("cell unmeasured");
if(!(i>=0 && i<j && j<k && k<l)) { console.error("headline order wrong", i,j,k,l); process.exit(1); }
' "$O" || fail "losses not listed first"
# Table rows: loss row before win row within a format is covered by the headline; check no WASM data => no claims.
E="$T/empty.html"
! grep -q 'class="cell loss"\|class="cell win"' "$E" || fail "claims without WASM data"
grep -q 'not yet measured' "$E" || fail "empty state missing"
# --- #1057 / HoP: L labelled 1× CPU; L 4× is exactly "not yet measured"; no cross-throttle compares.
node - "$T" <<'JS'
const fs = require('fs');
const T = process.argv[2];
const m = (med, spread = 0.02, ci) => {
  const o = { median: med, min: med * (1 - spread), max: med * (1 + spread), p95: med };
  if (ci) o.median_ci95 = ci;
  return o;
};
const hostA = { id: 'host-a', cpu: 'TestCPU', cores: 4, kind: 'ci' };
const row = (fid, engine, fp, extra = {}) => ({
  commit: 'abcdef1234', date: '2026-12-07T00:00:00Z', engine, fixture_id: fid, mode: 'cold',
  cpu_throttle: extra.cpu_throttle ?? 1, chrome_version: '156.0.1', runner: 'ci', host: hostA,
  n: extra.n ?? 10, fixture_sha256: extra.sha ?? 'sha-L',
  metrics: { first_paint_ms: m(fp, 0.02, extra.ci), JSHeapUsedSize: m(1e7) },
});
const rows = [
  // L at 1×, same host, same fixture bytes, n=10 with CI
  row('xlsx-L', 'ts', 200, { ci: [190, 210] }),
  row('xlsx-L', 'wasm', 300, { ci: [280, 320], ci_job: '999' }), // loss at 1×
  row('docx-L', 'ts', 200, { ci: [190, 210] }),
  row('docx-L', 'wasm', 80, { ci: [70, 90] }), // win at 1×
  // S at 4× only, with a unique 4× value that must not leak into any 1× L cell
  row('xlsx-S', 'ts', 8888.8, { cpu_throttle: 4, sha: 'sha-S' }),
  row('xlsx-S', 'wasm', 7777.7, { cpu_throttle: 4, sha: 'sha-S' }),
  // Adversarial: L wasm at 4× only (no L ts at 4×) must not be compared with L ts at 1×
  row('pptx-L', 'ts', 100, { ci: [90, 110] }),
  row('pptx-L', 'wasm', 10, { cpu_throttle: 4, sha: 'sha-L' }),
];
fs.writeFileSync(`${T}/l.jsonl`, rows.map(r => JSON.stringify(r)).join('\n') + '\n');
JS

node scripts/ci/gen-benchmarks.mjs "$T/l.jsonl" "$T/l.html" "" "$T/prov.json" >/dev/null
node scripts/ci/gen-perf-dashboard.mjs "$T/l.jsonl" "$T/dash.html" >/dev/null
L="$T/l.html"
D="$T/dash.html"

# 2) L 1× rows are labelled 1× CPU; L 4× reads exactly "not yet measured"
grep -q 'xlsx-L <span class="muted">1× CPU</span>' "$L" || fail "xlsx-L 1× row not labelled 1× CPU"
grep -q 'Excel (.xlsx) · L</b><span class="muted">1× CPU</span>' "$L" || fail "headline xlsx-L missing 1× CPU label"
# The L 4× section / column uses the exact phrase, not an em-dash or a blank.
grep -q '<h3>L at 4× CPU</h3>' "$L" || fail "L 4× section missing"
# Every L 4× fixture cell is followed by "not yet measured" (TS, WASM, verdict).
node -e '
const s=require("fs").readFileSync(process.argv[1],"utf8");
const start=s.indexOf("<h3>L at 4× CPU</h3>");
if(start<0) { console.error("no L 4x section"); process.exit(1); }
const chunk=s.slice(start, s.indexOf("<h2>All results</h2>"));
for (const fmt of ["Excel (.xlsx)","Word (.docx)","PowerPoint (.pptx)"]) {
  if(!chunk.includes(fmt+" · L") || !chunk.includes("4× CPU") || !chunk.includes("not yet measured")) {
    console.error("L 4x cell incomplete for", fmt); process.exit(1);
  }
}
if (chunk.includes("8888") || chunk.includes("7777") || chunk.includes("× the TS")) {
  console.error("L 4x section leaked 1x/4x S numbers or a comparison"); process.exit(1);
}
' "$L" || fail "L 4× section is not exactly not-yet-measured, or leaked other numbers"

# 4× results table for Excel: xlsx-L labelled 4× CPU, cells are the exact phrase.
grep -q 'xlsx-L <span class="muted">4× CPU</span>' "$L" || fail "xlsx-L 4× table row missing"
# The 4× xlsx-L verdict td is exactly not yet measured (class=na).
node -e '
const s=require("fs").readFileSync(process.argv[1],"utf8");
const re=/xlsx-L <span class="muted">4× CPU<\/span><\/td>\s*<td data-label="TS"[^>]*>\s*<span class="na">not yet measured<\/span>\s*<\/td>\s*<td data-label="WASM"[^>]*>\s*<span class="na">not yet measured<\/span>\s*<\/td>\s*<td class="na">not yet measured<\/td>/;
if(!re.test(s)) { console.error("xlsx-L 4x row cells are not exactly \"not yet measured\""); process.exit(1); }
' "$L" || fail "xlsx-L 4× verdict is not exactly \"not yet measured\""

# /perf/ table: L 4× column is "not yet measured", not an em dash, and not the unique S 4× value.
grep -q 'xlsx-L' "$D" || fail "dashboard missing xlsx-L"
grep -q 'not yet measured' "$D" || fail "dashboard missing \"not yet measured\""
node -e '
const s=require("fs").readFileSync(process.argv[1],"utf8");
const tr="<tr>"+s.split("<tr>").find(t=>t.includes(">xlsx-L<"));
if(!tr.includes(">xlsx-L<")) { console.error("no xlsx-L row"); process.exit(1); }
const tds=[...tr.matchAll(/<td[^>]*>([\s\S]*?)<\/td>/g)].map(m=>m[1].trim());
// Fixture, Tier, TS first_paint 1×, TS first_paint 4×, ...
if(!tds[3] || !tds[3].includes("not yet measured") || tds[3].includes("—")) {
  console.error("xlsx-L 4x cell is not exactly \"not yet measured\"", tds[3], tds); process.exit(1);
}
if(tds.some(t=>t.includes("8888")||t.includes("7777"))) {
  console.error("xlsx-L row carried over the S 4x value", tds); process.exit(1);
}
' "$D" || fail "dashboard L 4× column wrong"

# 3) No table/chart/summary compares rows at different throttle levels.
# The 1× xlsx-L ratio must be 300/200=1.50, not mixed with S 4× 7777/8888 or pptx-L 4× wasm=10 vs 1× ts=100.
grep -q 'WASM 1.50× the TS time (loss)' "$L" || fail "xlsx-L 1× loss missing"
! grep -q '0.10×' "$L" && ! grep -q '0.1×' "$L" || fail "pptx-L 1× TS was compared with 4× WASM"
# 4× S comparison, if shown, must live only in a 4× table (caption contains 4× CPU) and use 7777/8888, never sit in a 1× captioned table.
node -e '
const s=require("fs").readFileSync(process.argv[1],"utf8");
// Find every table. If a caption mentions 1× CPU, the tbody must not contain 8888/7777 or a 4× CPU label on a data row.
const tables=s.split("<table").slice(1).map(t=>t.slice(0,t.indexOf("</table>")));
for (const t of tables) {
  const cap=(t.match(/<caption>([\s\S]*?)<\/caption>/)||[])[1]||"";
  const body=t.includes("<tbody>")?t.slice(t.indexOf("<tbody>")):t;
  if(cap.includes("1× CPU") && (body.includes("8888") || body.includes("7777") || body.includes(">4× CPU<") || body.includes("4× CPU</span>"))) {
    console.error("1x table contains 4x numbers or 4x labels"); process.exit(1);
  }
  if(cap.includes("4× CPU") && body.includes("xlsx-L") && (body.includes("200 ms") || body.includes("300 ms") || body.includes("1.50×"))) {
    console.error("4x table contains 1x L numbers or the 1x ratio"); process.exit(1);
  }
}
// The 1× headline chart must not include a 4× point: only measured 1× statuses are plotted, L 4× is unmeasured.
const chart=s.slice(s.indexOf("<svg"), s.indexOf("</svg>")+6);
if(chart.includes("4×") || chart.includes("8888")) { console.error("1x chart includes 4x data"); process.exit(1); }
' "$L" || fail "a table or chart compared different throttle levels"

# n and 95% CI shown on the n=10 L row; no invented CI.
grep -q 'n=10' "$L" || fail "n not shown on L 1× row"
grep -q '95% CI' "$L" || fail "95% CI missing on n=10 L row"

echo "test_gen_benchmarks: ok"
