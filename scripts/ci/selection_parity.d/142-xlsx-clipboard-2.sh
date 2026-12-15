#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx copy, paste and move inside the workbook (#778): Ctrl+C / Ctrl+V keeps formats and merges, Paste Formatting, the Paste
# Options button (one undo step), and dragging the selection border (move with references, Ctrl+drag copy, replace question,
# Escape, refusals).
set -euo pipefail
echo "selection: xlsx clipboard 2 (chromium)"
( cd tests/interaction && bun ./xlsx-clipboard-2.mjs ) || {
  echo "selection: xlsx clipboard 2 FAIL" >&2
  exit 1
}
