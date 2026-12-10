#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# pptx ribbon regroup (#1168) and the contextual Table Layout tab (#1211): Insert, Slide Show and View list PowerPoint's groups
# in PowerPoint's order; Table Layout shows for a cell caret or a selected table and goes when the selection leaves it; Insert
# Above/Below/Left/Right and Delete Rows/Columns/Table each change the table in one undo step and survive a save and reopen.
set -euo pipefail
echo "selection: pptx ribbon regroup and Table Layout tab (chromium)"
( cd tests/interaction && bun ./pptx-ribbon-regroup.mjs ) || {
  echo "selection: pptx ribbon regroup and Table Layout tab FAIL" >&2
  exit 1
}
