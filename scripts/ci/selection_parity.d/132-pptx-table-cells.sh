#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# pptx table cells: click selects, typing/F2/double-click edit, Tab and Shift+Tab move (Tab in the last cell adds a row), Esc leaves, Undo, merged-cell refusals.
set -euo pipefail
echo "selection: pptx table cells (select, edit, Tab, undo, merged refusals) (chromium)"
( cd tests/interaction && bun ./pptx-table-cells.mjs ) || { echo "selection: pptx table cells FAIL" >&2; exit 1; }
