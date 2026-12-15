#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx menu gaps (#1197): the cell right-click menu lists Excel's rows in Excel's order with Format Cells… (Ctrl+1) and
# shortcut hints; a right-click on the status bar opens Customize Status Bar (Average, Count, Numerical Count, Minimum,
# Maximum, Sum), the tick changes the bar at once, the choice survives a reload, and a blocked localStorage uses the defaults.
set -euo pipefail
echo "selection: xlsx menus (${SELECTION_BROWSERS:-chromium})"
( cd tests/interaction && bun ./xlsx-menus.mjs ) || {
  echo "selection: xlsx menus FAIL" >&2
  exit 1
}
