#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx Sort & Filter (#577): Data tab sort, Custom Sort dialog, the AutoFilter arrow menu (checklist, search,
# conditions), "N of M records found", Ctrl+Shift+L, Alt+Down, undo, a file that opens filtered, the merged-cell
# refusal, the read-only viewer (filters, never sorts), and the 100k-cell timings.
set -euo pipefail
echo "selection: xlsx sort and filter (chromium)"
( cd tests/interaction && bun ./xlsx-sort-filter.mjs ) || {
  echo "selection: xlsx sort and filter FAIL" >&2
  exit 1
}
