#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx Insert > Charts (#606): Insert Chart from the selected range (column, bar, line, pie), the chart selected,
# moved, resized and deleted with undo/redo, saved chart parts that reopen and paint, and a refused empty or
# all-text selection.
set -euo pipefail
echo "selection: xlsx Insert Chart (chromium)"
( cd tests/interaction && bun ./xlsx-insert-chart.mjs ) || {
  echo "selection: xlsx insert chart FAIL" >&2
  exit 1
}
