#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Open-stage timings (perf/stages/run.mjs): first paint, everything loaded and editable, for the loader on main
# and on this commit, with no added latency and with 40 ms per request (an app served over a network).
# A second table times main's loader and this commit's with the scripts and engine served compressed, as a deployed app serves
# them (docs/fast-loading.md), so it shows what a user waits for rather than the raw-file download.
# Report only: prints a table to the job summary and never fails the job. Run by perf.sh after the history gate.
#   STAGES_FIXTURES (default pptx-S,pptx-L,docx-S,docx-L,xlsx-S,xlsx-L) · STAGES_RUNS (5) · STAGES_LATENCY (0,40)
#   STAGES_COMPRESSED_LATENCY (40; empty skips the compressed table)
set -uo pipefail
cd "$(dirname "$0")/../.."
ROOT=$PWD
FIX="${STAGES_FIXTURES:-pptx-S,pptx-L,docx-S,docx-L,xlsx-S,xlsx-L}"
[ -f packages/nitro-xml/pkg/nitro_xml_wasm_bg.wasm ] || bash scripts/build-wasm.sh || exit 0
# L tiers are generated on demand.
python3 fixtures/gen/generate.py --id gen-pptx-slides-200 --id gen-docx-pages-500 --id gen-xlsx-cells-1m >/dev/null || true
( cd perf && { [ -d node_modules/playwright-core ] || npm ci --no-audit --no-fund; } \
  && { npx --no-install playwright-core install --with-deps chromium || npx --no-install playwright-core install chromium; } ) >/dev/null || {
  echo "stages: Playwright Chromium unavailable, skipped"; exit 0; }
# main's loader beside this commit's, both on this commit's wasm, so the table compares loader changes.
BASE="$ROOT/packages/nitro-xml/loader-base"
rm -rf "$BASE"
if git fetch --quiet --depth=1 origin main 2>/dev/null && git archive FETCH_HEAD packages/nitro-xml/loader | tar -x -C /tmp; then
  mv /tmp/packages/nitro-xml/loader "$BASE" && rm -rf /tmp/packages
  LOADERS="loader-base,loader"
else
  LOADERS="loader"
fi
OUT=/tmp/stages-out; mkdir -p "$OUT"
status=0
node perf/stages/run.mjs --loader "$LOADERS" --fixtures "$FIX" --runs "${STAGES_RUNS:-5}" \
  --latency "${STAGES_LATENCY:-0,40}" --json "$OUT/stages.json" --md "$OUT/stages.md" --waterfall "$OUT/waterfall.md" || status=$?
CLAT="${STAGES_COMPRESSED_LATENCY-40}"
if [ -n "$CLAT" ]; then
  node perf/stages/run.mjs --loader "$LOADERS" --fixtures "$FIX" --runs "${STAGES_RUNS:-5}" --latency "$CLAT" --compress \
    --json "$OUT/stages-compressed.json" --md "$OUT/stages-compressed.md" --waterfall "$OUT/waterfall-compressed.md" || status=$?
fi
rm -rf "$BASE"
if [ -f "$OUT/stages.md" ]; then
  {
    echo "### Open stages (ms since navigation, median, editable element; loader-base = main)"
    echo ""
    cat "$OUT/stages.md"
    echo ""
    if [ -s "$OUT/waterfall.md" ]; then
      echo "<details><summary>Requests before first paint (last run, with latency)</summary>"
      echo ""
      cat "$OUT/waterfall.md"
      echo ""
      echo "</details>"
      echo ""
    fi
    if [ -f "$OUT/stages-compressed.md" ]; then
      echo "### Open stages, served compressed like a deployed app (loader-base = main)"
      echo ""
      cat "$OUT/stages-compressed.md"
      echo ""
      if [ -s "$OUT/waterfall-compressed.md" ]; then
        echo "<details><summary>Requests before first paint, compressed (last run)</summary>"
        echo ""
        cat "$OUT/waterfall-compressed.md"
        echo ""
        echo "</details>"
        echo ""
      fi
    fi
  } | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"
fi
[ "$status" -eq 0 ] || echo "stages: run.mjs exited $status (report only)"
exit 0
