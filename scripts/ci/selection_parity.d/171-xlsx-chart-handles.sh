#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx charts behave like Excel's (#1262, Charts): a new chart lands right of the data of its rows at 5 in by 3 in, a selected
# chart shows eight handles that each resize from their side (Shift on a corner keeps the proportions) with the saved anchor
# following, arrow keys nudge it one pixel, every drag and keypress is one Ctrl+Z, a chart of one series has no legend, and a
# chart across the freeze line is painted in every pane (its frozen part stays, the rest scrolls).
set -euo pipefail
echo "selection: xlsx chart handles (${SELECTION_BROWSERS:-chromium})"
( cd tests/interaction && bun ./xlsx-chart-handles.mjs ) || {
  echo "selection: xlsx chart handles FAIL" >&2
  exit 1
}
