#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx Print Titles (#1306): rows to repeat at top open every printed page after the first (page 1 is not doubled), the Print
# Titles box has Columns to repeat at left beside the rows and saves both as one name in Excel's form, a reopened file shows
# both fields, a file Excel wrote prints with its titles, and a field or name that cannot be read is refused, not ignored.
set -euo pipefail
echo "selection: xlsx print titles (chromium)"
( cd tests/interaction && bun ./xlsx-print-titles.mjs ) || {
  echo "selection: xlsx print titles FAIL" >&2
  exit 1
}
