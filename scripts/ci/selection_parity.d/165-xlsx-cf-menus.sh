#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx Home > Conditional Formatting menu (#1262): Highlight Cells Rules, Top/Bottom Rules, Data Bars, Color Scales, Icon Sets
# and Clear Rules open by mouse and by keyboard, one item of each applies and reads back from the saved file, all twenty icon
# sets write their own set, Clear Rules from the selection and the sheet, one Undo per rule, submenus stay on screen, the
# pointer crosses to a submenu on a diagonal, a refused rule reaches nitro-error, and Alt+F1 inserts the embedded column chart.
set -euo pipefail
echo "selection: xlsx cf menus (${SELECTION_BROWSERS:-chromium})"
( cd tests/interaction && bun ./xlsx-cf-menus.mjs ) || {
  echo "selection: xlsx cf menus FAIL" >&2
  exit 1
}
