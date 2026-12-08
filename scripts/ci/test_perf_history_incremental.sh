#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Simulate a 6 h job kill after the M pass of perf_history.sh record (#1057):
# S and M rows must already be on the perf-data branch, and /benchmarks/ must render L as
# "not yet measured". No real Playwright run; uses perf_run_stub.sh and a local bare remote.
set -euo pipefail
cd "$(dirname "$0")/../.."
ROOT=$PWD
T=$(mktemp -d)
trap 'git worktree list --porcelain 2>/dev/null | awk "/^worktree /{print \$2}" | while read -r w; do
  case "$w" in "$T"/*) git worktree remove --force "$w" 2>/dev/null || true ;; esac
done; git update-ref -d refs/remotes/perf-data-push/perf-data 2>/dev/null || true; rm -rf "$T"' EXIT

fail() { echo "FAIL: $*" >&2; exit 1; }

git init --bare --initial-branch=perf-data "$T/remote.git" >/dev/null
OUT="$T/out"
mkdir -p "$OUT"

# Instant measurements; stop after M is published (stands in for the runner killing the job at 6 h).
set +e
PERF_SKIP_INSTALL=1 \
PERF_LARGE=0 \
PERF_RUN="$ROOT/scripts/ci/perf_run_stub.sh" \
PERF_DATA_REMOTE="$T/remote.git" \
PERF_HISTORY_STOP_AFTER=M \
PERF_ITER=2 \
PERF_ITER_L=2 \
bash "$ROOT/scripts/ci/perf_history.sh" record "$OUT"
rc=$?
set -e
[ "$rc" -ne 0 ] || fail "expected a non-zero exit after the simulated kill (got $rc)"

# History must come from the remote perf-data branch, not only the local out dir (the job is dead).
git --git-dir="$T/remote.git" show perf-data:perf/history.jsonl >"$T/history.jsonl" \
  || fail "perf-data branch missing or has no perf/history.jsonl"

python3 - "$T/history.jsonl" <<'PY' || fail "S/M rows missing or L rows were published"
import json, sys
rows = [json.loads(l) for l in open(sys.argv[1]) if l.strip() and not l.startswith("{") or "fixture_id" in l]
# skip override-only lines
rows = [r for r in rows if r.get("fixture_id") and r.get("host", {}).get("id") == "test-host-incremental"]
fids = {(r["fixture_id"], r["engine"], r.get("cpu_throttle", 1), r["mode"]) for r in rows}
needed = []
for size in "SM":
    for fmt in ("xlsx", "docx", "pptx"):
        for eng in ("ts", "wasm"):
            for cpu in (1, 4):
                for mode in ("cold", "warm"):
                    needed.append((f"{fmt}-{size}", eng, cpu, mode))
missing = [n for n in needed if n not in fids]
if missing:
    print("missing S/M rows:", missing[:8], "…", file=sys.stderr)
    sys.exit(1)
leaked = [r["fixture_id"] for r in rows if r["fixture_id"].endswith("-L")]
if leaked:
    print("L rows were published after a kill at M:", leaked, file=sys.stderr)
    sys.exit(1)
print(f"ok: {len(rows)} incremental test rows on perf-data; no L")
PY

node "$ROOT/scripts/ci/gen-benchmarks.mjs" "$T/history.jsonl" "$T/bench.html" >/dev/null
# L is unmeasured on the public page; S and M at 1× are present and not labelled as L 4× leakage.
grep -q 'xlsx-S <span class="muted">1× CPU</span>' "$T/bench.html" || fail "xlsx-S 1× row missing on /benchmarks/"
grep -q 'xlsx-M <span class="muted">1× CPU</span>' "$T/bench.html" || fail "xlsx-M 1× row missing on /benchmarks/"
# L 4× and L 1× (no rows) must read exactly "not yet measured"
grep -q '<h3>L at 4× CPU</h3>' "$T/bench.html" || fail "L 4× section missing"
node -e '
const s=require("fs").readFileSync(process.argv[1],"utf8");
const start=s.indexOf("<h3>L at 4× CPU</h3>");
const chunk=s.slice(start, s.indexOf("<h2>All results</h2>"));
for (const fmt of ["Excel (.xlsx)","Word (.docx)","PowerPoint (.pptx)"]) {
  if(!chunk.includes(fmt+" · L") || !chunk.includes("4× CPU") || !chunk.includes("not yet measured")) {
    console.error("L 4x cell incomplete for", fmt); process.exit(1);
  }
}
// Headline L 1× cells have no same-host WASM+TS pair, so they are not yet measured.
const grid=s.slice(s.indexOf("<ul class=\"grid\">"), s.indexOf("</ul>", s.indexOf("<ul class=\"grid\">")));
if(!/Excel \(\.xlsx\) · L/.test(grid) || !grid.includes("1× CPU") || !grid.includes("not yet measured")) {
  console.error("headline L 1× is not not-yet-measured"); process.exit(1);
}
if(chunk.includes("× the TS") || grid.includes("cell loss") && grid.includes(" · L") && /cell loss[\s\S]* · L/.test("x")) {}
' "$T/bench.html" || fail "L does not render as not yet measured"

# The 1× L results table, if present, must not carry S/M numbers; canonical L 4× row is exact phrase.
node -e '
const s=require("fs").readFileSync(process.argv[1],"utf8");
const re=/xlsx-L <span class="muted">4× CPU<\/span><\/td>\s*<td data-label="TS"[^>]*>\s*<span class="na">not yet measured<\/span>\s*<\/td>\s*<td data-label="WASM"[^>]*>\s*<span class="na">not yet measured<\/span>\s*<\/td>\s*<td class="na">not yet measured<\/td>/;
if(!re.test(s)) { console.error("xlsx-L 4x row is not exactly not yet measured"); process.exit(1); }
' "$T/bench.html" || fail "xlsx-L 4× is not exactly \"not yet measured\""

node "$ROOT/scripts/ci/gen-perf-dashboard.mjs" "$T/history.jsonl" "$T/dash.html" >/dev/null
node -e '
const s=require("fs").readFileSync(process.argv[1],"utf8");
// Canonical fmt-TIER aggregate rows are hidden when the seeded history has per-fixture rows,
// so S/M may not appear under the names xlsx-S / xlsx-M. L has no rows, so any L 4× cell
// must still be "not yet measured", never a number carried over from S or M.
for (const fid of ["xlsx-L","docx-L","pptx-L"]) {
  const trs=s.split("<tr>").filter(t=>t.includes(">"+fid+"<"));
  for (const tr of trs) {
    const tds=[...tr.matchAll(/<td[^>]*>([\s\S]*?)<\/td>/g)].map(m=>m[1].trim());
    if(tds[3] && !tds[3].includes("not yet measured")) { console.error(fid,"4x cell",tds[3]); process.exit(1); }
  }
}
' "$T/dash.html" || fail "dashboard L 4× check failed"

echo "test_perf_history_incremental: ok"
