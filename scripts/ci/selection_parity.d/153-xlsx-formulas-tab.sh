#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx F4 and the Formulas tab (#1262): F4 cycles the reference at the caret in the cell editor and the formula bar, F4 outside
# editing repeats the last format action as one undo step, the Formulas tab has Excel's groups in order, Insert Function
# (Shift+F3 and the tab button) filters as you type and inserts `=NAME(` with the caret inside, Esc cancels, Trace
# Precedents / Dependents select the cells a formula reads or feeds, and Show Formulas toggles the cells.
set -euo pipefail
echo "selection: xlsx F4 and Formulas tab (chromium)"
( cd tests/interaction && bun ./xlsx-formulas-tab.mjs ) || {
  echo "selection: xlsx formulas tab FAIL" >&2
  exit 1
}
