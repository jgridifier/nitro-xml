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
echo "test_gen_benchmarks: ok"
