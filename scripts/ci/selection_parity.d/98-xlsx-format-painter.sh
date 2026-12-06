#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx Format Painter (#589): Home > Clipboard brush (click paints once, double-click until Esc), Ctrl+Shift+C / V,
# tiling over a larger target, whole row and column sizes, a refused paint over part of a merge, and one undo
# step per paint.
set -euo pipefail
echo "selection: xlsx Format Painter (chromium)"
( cd tests/interaction && bun ./xlsx-format-painter.mjs ) || {
  echo "selection: xlsx format painter FAIL" >&2
  exit 1
}
