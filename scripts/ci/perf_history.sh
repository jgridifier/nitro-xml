#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# History + regression gate (#8). Called by perf.sh. Usage: perf_history.sh gate|record <out_dir>
#   gate   PR: measure S/M at 1x, compare to the last 5 main entries (perf-data branch), never append.
#   record main/nightly/dispatch: measure (S/M at 1x and 4x, L at 1x), append to history.jsonl on perf-data.
# Env: PERF_HISTORY_FIXTURES (default xlsx-S,xlsx-M,docx-S,docx-M,pptx-S,pptx-M), PERF_ITER, PERF_TIMEOUT_MS (1x, default 120000),
#      record only: PERF_HISTORY_L_FIXTURES (xlsx-L,docx-L,pptx-L), PERF_ITER_L (5), PERF_L_TIMEOUT_MS (360000), PERF_LARGE=0 (skip the large-file track, perf_large.sh),
#      PERF_LABELS / PR_BODY (override, see perf/gate.mjs). Never edits .github/workflows/.
set -euo pipefail
cd "$(dirname "$0")/../.."
mode="$1"; OUT="$2"
FIX="${PERF_HISTORY_FIXTURES:-xlsx-S,xlsx-M,docx-S,docx-M,pptx-S,pptx-M}"
HIST="$OUT/history.jsonl"

# History lives on the perf-data branch (main stays clean); fall back to the seeded copy on this branch.
if git fetch --depth=1 origin perf-data 2>/dev/null && git show FETCH_HEAD:perf/history.jsonl >"$HIST" 2>/dev/null; then
  echo "perf_history: history from origin/perf-data ($(wc -l <"$HIST") lines)"
else
  cp perf/history.jsonl "$HIST"
  echo "perf_history: no perf-data branch yet; using committed perf/history.jsonl"
fi

(cd perf && npm ci --silent)
# run.mjs launches Playwright's chromium channel; install the build matching perf/'s pinned playwright-core
# (other jobs install via parity/visual's Playwright, which may pin a different chromium revision).
echo "perf_history: installing Playwright chromium"
( cd perf && npx --no-install playwright-core install --with-deps chromium ) \
  || ( cd perf && npx --no-install playwright-core install chromium )
# run.mjs needs perf/dist/ts/*.js (upstream TS bundles); build them once (bun is installed by perf.sh).
export PATH="$HOME/.bun/bin:$PATH"
if [ ! -f perf/dist/ts/xlsx.js ] || [ ! -f perf/dist/ts/docx.js ] || [ ! -f perf/dist/ts/pptx.js ]; then
  git submodule update --init --depth 1 upstream
  node perf/build-ts.mjs
fi
RUNS="$OUT/runs.jsonl"; : >"$RUNS"
# Large-file track (gate: smoke sizes, informational; record: full sizes, appended to history). PERF_LARGE=0 skips it.
if [ "${PERF_LARGE:-1}" = 1 ]; then
  bash scripts/ci/perf_large.sh "$mode" "$OUT"
  [ -f "$OUT/large/large.jsonl" ] && cat "$OUT/large/large.jsonl" >>"$RUNS"
fi
# Per-load harness timeout (run.mjs --timeout; a wall-clock limit for one page load, not a perf bar).
# 120 s at 1x, scaled by the CPU throttle: a 4x-throttled load takes ~4x as long (#1057).
PERF_TIMEOUT_MS="${PERF_TIMEOUT_MS:-120000}"
pass() { # pass <fixtures> <throttle> <cold|warm> <iterations> <timeout ms> <tag>
  node perf/run.mjs --engine ts,wasm --mode "$3" --cpu-throttle "$2" --fixtures "$1" \
    --iterations "$4" --timeout "$5" --out "$OUT/run-$3-$2$6.json"
  cat "$OUT/run-$3-$2$6.jsonl" >>"$RUNS"
}
throttles=(1); [ "$mode" = record ] && throttles=(1 4)
for t in "${throttles[@]}"; do
  for m in cold warm; do
    pass "$FIX" "$t" "$m" "${PERF_ITER:-$([ "$m" = cold ] && echo 10 || echo 20)}" $((PERF_TIMEOUT_MS * t)) ""
  done
done
# record: the canonical L fixtures (#1057). On the CI runner one L full render takes 93-118 s (docx-L TS,
# pptx-L TS, xlsx-L WASM), so under the 120 s per-load timeout one of them timed out on every record run
# since L joined it, and at the S/M iteration counts the L tier alone is ~3.5 h at 1x. L therefore runs at
# 1x with its own per-load timeout and iteration count; L at 4x CPU is not recorded (tracked in #1057).
if [ "$mode" = record ]; then
  LFIX="${PERF_HISTORY_L_FIXTURES:-xlsx-L,docx-L,pptx-L}"
  for m in cold warm; do
    pass "$LFIX" 1 "$m" "${PERF_ITER_L:-5}" "${PERF_L_TIMEOUT_MS:-360000}" "-L"
  done
fi

if [ "$mode" = gate ]; then
  node perf/history-append.mjs --from "$RUNS" --history "$OUT/current.jsonl" --branch "${GITHUB_HEAD_REF:-pr}" --ci-job "${GITHUB_RUN_ID:-}"
  node perf/gate.mjs --current "$OUT/current.jsonl" --history "$HIST" --summary "$OUT/gate.md" --override-out "$OUT/override.json" \
    && rc=0 || rc=$?
  [ -n "${GITHUB_STEP_SUMMARY:-}" ] && cat "$OUT/gate.md" >>"$GITHUB_STEP_SUMMARY"
  exit "$rc"
fi

# record: append (plus any override record) and push to perf-data.
node perf/history-append.mjs --from "$RUNS" --history "$HIST" --branch main --ci-job "${GITHUB_RUN_ID:-}"
if [ -n "${PERF_OVERRIDE_REASON:-}" ]; then
  echo "{\"type\":\"override\",\"commit\":\"$(git rev-parse HEAD)\",\"date\":\"$(date -u +%FT%TZ)\",\"reason\":\"$PERF_OVERRIDE_REASON\"}" >"$OUT/override.json"
  node perf/history-append.mjs --from "$OUT/override.json" --history "$HIST"
fi
if [ -n "${GITHUB_ACTIONS:-}" ]; then
  short=$(git rev-parse --short HEAD)
  tmp=$(mktemp -d)
  # Always remove the temp worktree, even if the record fails below (#697).
  trap 'git worktree remove --force "$tmp" 2>/dev/null || true' EXIT
  if git fetch --depth=1 origin perf-data 2>/dev/null; then
    git worktree add -B perf-data "$tmp" FETCH_HEAD >/dev/null
  else
    git worktree add --detach "$tmp" HEAD >/dev/null
    git -C "$tmp" checkout --orphan perf-data >/dev/null
    git -C "$tmp" rm -rfq . 2>/dev/null || true
  fi
  mkdir -p "$tmp/perf" && cp "$HIST" "$tmp/perf/history.jsonl"
  git -C "$tmp" add -f perf/history.jsonl
  if git -C "$tmp" diff --cached --quiet; then
    # Nothing new to record (e.g. a rerun with identical measurements):
    # committing would exit 1 and, under `set -e`, fail the job (#697).
    echo "perf_history: history unchanged, nothing to record"
  else
    git -C "$tmp" -c user.name=perf-bot -c user.email=perf-bot@users.noreply.github.com commit -qm "perf: record $short"
    git -C "$tmp" push origin perf-data
  fi
fi
