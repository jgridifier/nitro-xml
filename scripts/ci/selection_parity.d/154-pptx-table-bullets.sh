#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# pptx table-cell lists (#1269): Bullets and Numbering toggle on the caret paragraph, a selection and a Tab-selected cell; Increase / Decrease List Level and Tab / Shift+Tab at the start of a bulleted paragraph change the level; the cell paints the marker and the ribbon buttons follow the caret paragraph; each action is one undo step; a:pPr attributes the edit does not touch survive save and the reopened table paints its list.
set -euo pipefail
echo "selection: pptx table cell lists (bullets, numbering, list level, Tab, ribbon state, undo, reopen) (chromium)"
( cd tests/interaction && bun ./pptx-table-bullets.mjs ) || { echo "selection: pptx table cell lists FAIL" >&2; exit 1; }
