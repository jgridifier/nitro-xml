#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Assembles the Pages site into _site/:
#   /             plan (docs/)
#   /demo/        live WASM demos (normal + embedded × xlsx/docx/pptx)
#   /perf/        perf scoreboard dashboard (generated from perf/history.jsonl; #9)
#   /benchmarks/  public benchmark report from history.jsonl (#495)
#
# Called by .github/workflows/pages.yml. Agents must not edit that workflow —
# ask Jared to set Pages source to "GitHub Actions" and repo variable
# PAGES_DEPLOY=actions so actions/deploy-pages runs.
set -euo pipefail
cd "$(dirname "$0")/../.."
ROOT=$PWD

rm -rf _site
mkdir -p _site
cp -R docs/. _site/

# --- Live demos (not counted toward the loader brotli budget) ---
bash "$ROOT/scripts/build-wasm.sh"
mkdir -p _site/demo
# Demo sources (HTML/JS/CSS/samples). Do not vendor nitro-xml from a local tree.
cp -R "$ROOT/demo/." "_site/demo/"
rm -rf "_site/demo/nitro-xml"
mkdir -p _site/demo/nitro-xml/loader _site/demo/nitro-xml/pkg
# Vendor loader + pkg with paths matching packages/nitro-xml (bootstrap uses ../pkg).
cp -R "$ROOT/packages/nitro-xml/loader/." "_site/demo/nitro-xml/loader/"
rm -rf "_site/demo/nitro-xml/loader/test"
cp -R "$ROOT/packages/nitro-xml/pkg/." "_site/demo/nitro-xml/pkg/"

# Build stamp shown in the demo footer.
printf '{"sha":"%s","date":"%s"}\n' "$(git -C "$ROOT" rev-parse --short HEAD 2>/dev/null || echo dev)" "$(date -u +%F)" > _site/demo/build.json

# Sanity: sample fixtures + wasm present
test -f _site/demo/samples/sample.xlsx
test -f _site/demo/samples/sample.docx
test -f _site/demo/samples/sample.pptx
test -f _site/demo/nitro-xml/pkg/nitro_xml_wasm_bg.wasm
test -f _site/demo/nitro-xml/loader/index.js

# --- Perf scoreboard dashboard (#9) ---
# /perf/ is the static chart dashboard (perf/dashboard) reading a relative history.jsonl;
# history.jsonl.js is a script-tag copy so a file:// copy of the folder also works.
# /perf/table.html keeps the latest-values table. Never edits .github/workflows/.
HIST="${PERF_HISTORY:-$ROOT/perf/history.jsonl}"
mkdir -p _site/perf
cp "$ROOT/perf/dashboard/index.html" "$ROOT/perf/dashboard/dashboard.js" _site/perf/
if [ -f "$HIST" ]; then
  cp "$HIST" _site/perf/history.jsonl
  node -e 'const fs=require("fs");fs.writeFileSync(process.argv[2],"window.NITRO_HISTORY_JSONL="+JSON.stringify(fs.readFileSync(process.argv[1],"utf8"))+";\n")' "$HIST" _site/perf/history.jsonl.js
  node "$ROOT/scripts/ci/gen-perf-dashboard.mjs" "$HIST" _site/perf/table.html
  echo "pages: perf dashboard written to _site/perf/"
else
  echo "pages: perf/history.jsonl not found; dashboard will show a load error" >&2
fi

# --- Public benchmarks report (#495); site dir lets it measure shipped bundle sizes ---
mkdir -p _site/benchmarks
# Pass history if it exists; gen-benchmarks.mjs shows "not yet measured" if rows are absent.
_BENCH_HIST="$( [ -f "$HIST" ] && echo "$HIST" || echo /dev/null )"
node "$ROOT/scripts/ci/gen-benchmarks.mjs" "$_BENCH_HIST" _site/benchmarks/index.html _site
echo "pages: benchmarks page written to _site/benchmarks/index.html"

msg="pages: plan + /demo/ (wasm $(du -h _site/demo/nitro-xml/pkg/nitro_xml_wasm_bg.wasm | awk '{print $1}')) + /perf/ dashboard + /benchmarks/ report assembled"
echo "$msg"
if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  echo "$msg" >> "$GITHUB_STEP_SUMMARY"
fi
exit 0
