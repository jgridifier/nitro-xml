#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# pptx table cells: a click puts the caret at the click point, text selection inside a cell, the frame selects the table, Tab selects the next cell's text (and adds a row at the end), Esc leaves, Undo, a one-space cell, the Insert > Table grid and dialog, merged-cell refusals.
set -euo pipefail
echo "selection: pptx table cells (caret, Tab, grid picker, undo, merged refusals) (chromium)"
( cd tests/interaction && bun ./pptx-table-cells.mjs ) || { echo "selection: pptx table cells FAIL" >&2; exit 1; }
