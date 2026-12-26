#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Large-file perf track. Called by perf_history.sh (after Playwright chromium and perf/ deps are in place).
#   perf_large.sh gate|record <out_dir>
#   gate    smoke sizes (about a tenth: 25-section docx, 10k-row sheets, 40 slides), fixture ids large-smoke-*; the numbers
#           are INFORMATIONAL: they go to the job summary and the history comparison, which has them disarmed (perf/thresholds.json).
#   record  full sizes (docx about 300 pages, xlsx 100,000 rows x 20 columns, a 50-sheet workbook, 1,000,000 cells, 200 slides),
#           fixture ids large-*; appended to the history like every other row, so they show on the dashboard.
# Writes <out_dir>/large/large.{json,jsonl,md}; perf_history.sh appends large.jsonl to its runs file.
# Generates fixtures into a temp dir at run time (scripts/ci/perf/gen-large.mjs); nothing generated is committed.
# Env: PERF_LARGE_SIZE=smoke|full overrides the size, PERF_LARGE_ONLY=id,id limits the fixtures, PERF_CHROME=/path/chrome.
# This step never fails the job: a broken large run prints a warning and leaves whatever it measured.
set -uo pipefail
cd "$(dirname "$0")/../.."
mode="$1"; OUT="$2/large"
size="${PERF_LARGE_SIZE:-$([ "$mode" = record ] && echo full || echo smoke)}"
only=()
[ -n "${PERF_LARGE_ONLY:-}" ] && only=(--only "$PERF_LARGE_ONLY")
rm -rf "$OUT"; mkdir -p "$OUT"
# What editing feels like on everyday files (tests/perf/editing.mjs): the full demos, key and mouse input. Informational.
if [ "${PERF_EDITING:-1}" = 1 ]; then
  timeout -k 10 1200 node tests/perf/editing.mjs --out "$2/editing" || echo "::warning::perf_large: the editing measurement failed (see log)"
  [ -n "${GITHUB_STEP_SUMMARY:-}" ] && [ -f "$2/editing/editing.md" ] && cat "$2/editing/editing.md" >>"$GITHUB_STEP_SUMMARY"
fi
start=$(date +%s)
if ! node tests/perf/large-files.mjs --size "$size" --out "$OUT" ${only[@]+"${only[@]}"}; then
  echo "::warning::perf_large: at least one large-file measurement failed (see log); partial results kept"
fi
echo "perf_large: size=$size took $(( $(date +%s) - start )) s"
if [ -f "$OUT/large.md" ]; then
  cat "$OUT/large.md"
  [ -n "${GITHUB_STEP_SUMMARY:-}" ] && cat "$OUT/large.md" >>"$GITHUB_STEP_SUMMARY"
fi
exit 0
