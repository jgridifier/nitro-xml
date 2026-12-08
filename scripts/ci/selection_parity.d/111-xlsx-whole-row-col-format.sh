#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx whole rows and columns format through row and column styles (#1114): Ctrl+B on a selected column bolds the
# cells already there and the ones typed later, a row fill paints its empty cells, one Undo takes each back, and
# the saved file carries `<col style>` and `<row s customFormat>`.
set -euo pipefail
echo "selection: xlsx whole row/column format (chromium)"
( cd tests/interaction && bun ./xlsx-whole-row-col-format.mjs ) || {
  echo "selection: xlsx whole row/column format FAIL" >&2
  exit 1
}
