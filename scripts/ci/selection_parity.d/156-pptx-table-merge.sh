#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# pptx table Merge Cells, Split Cells and cell alignment (#1211), and the grid columns' ids (#1279): a drag or Shift+click selects
# a range of cells, Merge Cells merges it (one cell, the caret in it, Tab skips the covered cells, a range over part of a merge
# takes in all of it), Split Cells splits it back, Align Top/Center/Bottom paint where the text sits, each is one undo step and survives a
# save and reopen, and Insert Left/Right keep the authored column ids and give new columns ids of their own.
set -euo pipefail
echo "selection: pptx table merge, split and alignment (chromium)"
( cd tests/interaction && bun ./pptx-table-merge.mjs ) || {
  echo "selection: pptx table merge, split and alignment FAIL" >&2
  exit 1
}
