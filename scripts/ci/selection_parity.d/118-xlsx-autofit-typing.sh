#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx everyday typing (#1191): a typed date or Ctrl+Shift+4 widens a default-width column instead of painting ########,
# Wrap Text grows the row, Alt+Enter breaks a line in the cell editor and formula bar, Ctrl+; / Ctrl+Shift+: enter the
# date and time, columns and rows the file sized by hand keep their size, and one Ctrl+Z undoes the value with its size.
set -euo pipefail
echo "selection: xlsx autofit typing (chromium)"
( cd tests/interaction && bun ./xlsx-autofit-typing.mjs ) || {
  echo "selection: xlsx autofit typing FAIL" >&2
  exit 1
}
