#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx context menus (#557): right-click / Shift+F10 / Menu key on a cell, a row header and a column header open an
# Office-style role=menu; the click moves the selection unless it is inside it; rows run the ribbon's commands (Cut,
# Copy, Paste, Insert, Delete, Clear Contents) and the existing row/column size edits; a refused clipboard read is reported.
set -euo pipefail
echo "selection: xlsx context menu (chromium)"
( cd tests/interaction && bun ./xlsx-context-menu.mjs ) || {
  echo "selection: xlsx context menu FAIL" >&2
  exit 1
}
