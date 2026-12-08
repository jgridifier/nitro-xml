#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx Format Cells (#1059), Number tab: Ctrl+1, category and decimals with a live sample, OK as one undo step, the
# saved file reopening on the same category, a refused custom code shown in the dialog, Cancel changing nothing, and
# Increase / Decrease Decimal.
set -euo pipefail
echo "selection: xlsx Format Cells (chromium)"
( cd tests/interaction && bun ./xlsx-format-cells.mjs ) || {
  echo "selection: xlsx format cells FAIL" >&2
  exit 1
}
