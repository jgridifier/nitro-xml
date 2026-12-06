#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx: Delete Sheet on a sheet holding a file-loaded chart, then Ctrl+Z, brings the chart back on screen and in the
# saved workbook (#606).
set -euo pipefail
echo "selection: xlsx delete-sheet undo keeps the chart (chromium)"
( cd tests/interaction && bun ./xlsx-delete-sheet-undo-chart.mjs ) || {
  echo "selection: xlsx delete-sheet undo chart FAIL" >&2
  exit 1
}
