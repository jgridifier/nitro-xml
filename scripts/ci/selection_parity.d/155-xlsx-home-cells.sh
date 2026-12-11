#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx Home > Cells (#1262): the Format dropdown (row height, column width, AutoFit, default width, hide and unhide, sheet
# rename / move / colour), the Insert, Delete and Merge & Center split buttons, the Long Date, Fraction and Text number
# formats with Accounting's left-aligned symbol, and the hide / border / Format Cells (Font tab) / Shift+F11 /
# formula-bar shortcuts, each one Undo step, with a save and reopen for hide, merge across and the new formats.
set -euo pipefail
echo "selection: xlsx home cells (${SELECTION_BROWSERS:-chromium})"
( cd tests/interaction && bun ./xlsx-home-cells.mjs ) || {
  echo "selection: xlsx home cells FAIL" >&2
  exit 1
}
