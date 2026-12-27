#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# Alt KeyTips on the Excel and PowerPoint ribbon (#1262 slice G, #1285): a lone Alt badges the tabs, a tab letter badges its
# controls, a control's letters run it (B opens Borders, 1 bolds, FC opens Font Color, SH opens Shapes), multi-letter tips
# narrow, a menu a tip opens badges its entries and their letters run them (Alt H O I, Alt W F F, Alt H G A L), Esc steps back one
# level, a click or Alt again ends it, Alt+F1 / Alt+Down / Alt+Enter keep their jobs with no badges, Shift+F10 then C copies, Esc out
# of any menu gives the keyboard back to the sheet, and while a cell is edited the letters go to KeyTips, not the cell.
set -euo pipefail
echo "selection: ribbon KeyTips (${SELECTION_BROWSERS:-chromium})"
( cd tests/interaction && bun ./ribbon-keytips.mjs ) || {
  echo "selection: ribbon KeyTips FAIL" >&2
  exit 1
}
