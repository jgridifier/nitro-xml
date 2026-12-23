#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Assembles the Pages site into _site/:
#   /             landing page (docs/index.html); /plan/ is the project plan, /proposals.html the proposals
#   /assets/      shared site.css + site.js (every page links ../assets/site.css)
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
# NITRO_PAGES_SKIP_WASM=1 reuses an existing packages/nitro-xml/pkg (local previews only).
if [ -z "${NITRO_PAGES_SKIP_WASM:-}" ]; then bash "$ROOT/scripts/build-wasm.sh"; fi
mkdir -p _site/demo
# Demo sources (HTML/JS/CSS/samples). Do not vendor nitro-xml from a local tree.
cp -R "$ROOT/demo/." "_site/demo/"
rm -rf "_site/demo/nitro-xml"
mkdir -p _site/demo/nitro-xml/loader _site/demo/nitro-xml/pkg
# Vendor loader + pkg with paths matching packages/nitro-xml (bootstrap uses ../pkg).
cp -R "$ROOT/packages/nitro-xml/loader/." "_site/demo/nitro-xml/loader/"
rm -rf "_site/demo/nitro-xml/loader/test"
cp -R "$ROOT/packages/nitro-xml/pkg/." "_site/demo/nitro-xml/pkg/"
# The theme builder and agent kit import ../loader, so they sit beside it as in the package.
for d in theme agent; do [ -d "$ROOT/packages/nitro-xml/$d" ] && cp -R "$ROOT/packages/nitro-xml/$d" "_site/demo/nitro-xml/"; done

# Build stamp shown in the demo footer.
printf '{"sha":"%s","date":"%s"}\n' "$(git -C "$ROOT" rev-parse --short HEAD 2>/dev/null || echo dev)" "$(date -u +%F)" > _site/demo/build.json

# Rolling preview: if a `demo-next` branch exists (main + ready, green PRs merged
# by the lead agent), publish it at /next/demo/ so unmerged UI work is visible
# the next day. Best effort: a failure here must not break the main site.
if git -C "$ROOT" fetch -q origin demo-next 2>/dev/null; then
  NEXT="$ROOT/.next-wt"
  rm -rf "$NEXT"; git -C "$ROOT" worktree prune
  git -C "$ROOT" worktree add -f -q "$NEXT" FETCH_HEAD
  if ( cd "$NEXT" && bash scripts/build-wasm.sh ); then
    mkdir -p _site/next/demo/nitro-xml/loader _site/next/demo/nitro-xml/pkg
    cp -R "$NEXT/demo/." _site/next/demo/
    rm -rf _site/next/demo/nitro-xml
    mkdir -p _site/next/demo/nitro-xml/loader _site/next/demo/nitro-xml/pkg
    cp -R "$NEXT/packages/nitro-xml/loader/." _site/next/demo/nitro-xml/loader/
    rm -rf _site/next/demo/nitro-xml/loader/test
    cp -R "$NEXT/packages/nitro-xml/pkg/." _site/next/demo/nitro-xml/pkg/
    python3 - "$ROOT" "$NEXT" > _site/next/demo/build.json <<'PY'
import json, subprocess, sys, datetime
root, nxt = sys.argv[1:3]
sha = subprocess.check_output(["git", "-C", nxt, "rev-parse", "--short", "HEAD"], text=True).strip()
log = subprocess.run(["git", "-C", nxt, "log", "--format=%s", "origin/main..HEAD"], capture_output=True, text=True).stdout.splitlines()
print(json.dumps({"sha": sha, "date": datetime.date.today().isoformat(), "branch": "demo-next", "ahead_of_main": log}))
PY
    echo "pages: demo-next preview written to _site/next/demo/"
  else
    echo "pages: demo-next failed to build; skipping preview" >&2
  fi
  git -C "$ROOT" worktree remove --force "$NEXT" || true
fi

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
# perf-record (perf_history.sh) appends to perf/history.jsonl on the perf-data branch, seeded from main's
# copy, so it is the superset; main's committed copy is the fallback until perf-data exists (#1057).
HIST="${PERF_HISTORY:-}"
if [ -z "$HIST" ]; then
  HIST="$ROOT/perf/history.jsonl"
  _perf_data_hist="$(mktemp)"
  if git -C "$ROOT" fetch --depth=1 origin perf-data 2>/dev/null \
     && git -C "$ROOT" show FETCH_HEAD:perf/history.jsonl >"$_perf_data_hist" 2>/dev/null \
     && [ -s "$_perf_data_hist" ]; then
    HIST="$_perf_data_hist"
    echo "pages: perf history from origin/perf-data ($(wc -l <"$HIST") rows)"
  else
    echo "pages: no perf-data branch yet; perf history from main's perf/history.jsonl"
  fi
fi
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
