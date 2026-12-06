#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx Freeze Panes (#547): View > Freeze Panes / Top Row (also scrolled: the first visible row or column) / First Column / Unfreeze, frozen cells and headers keeping their
# bounding rects under wheel and keyboard scrolling, selection / edit / resize across the boundary, a file that opens
# frozen (edit and view mode), the saved <pane> and its reopen, and a fast scroll of the 100k-cell fixture (frame
# timing is measured, so Chromium only).
set -euo pipefail
echo "selection: xlsx freeze panes (chromium)"
( cd tests/interaction && SELECTION_BROWSERS=chromium bun ./xlsx-freeze.mjs ) || {
  echo "selection: xlsx freeze panes FAIL" >&2
  exit 1
}
