#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# Excel tables (#1466): the Table Design tab (name, resize, total row, style options, gallery), rows and columns typed next to
# a table, Tab from row to row, the table's own filter on the Data tab, and the status bar's totals.
set -euo pipefail
echo "selection: xlsx table design (chromium)"
( cd tests/interaction && bun ./xlsx-table-design.mjs ) || {
  echo "selection: xlsx table design FAIL" >&2
  exit 1
}
