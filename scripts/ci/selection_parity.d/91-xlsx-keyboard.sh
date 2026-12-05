#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx keyboard parity (#728, #729): Shift+Space / Ctrl+Space select the row / column, Ctrl+- / Ctrl+Shift+= delete and
# insert whole lines at once and ask the Insert / Delete dialog on a cell range (one undo step), and the Name Box
# follows every move of the outline.
set -euo pipefail
echo "selection: xlsx keyboard (chromium)"
( cd tests/interaction && bun ./xlsx-keyboard.mjs ) || {
  echo "selection: xlsx keyboard FAIL" >&2
  exit 1
}
