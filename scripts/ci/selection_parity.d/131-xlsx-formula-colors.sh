#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx formula colours (#1195 follow-ups): whole-column and whole-row references are coloured in the cell and the formula bar and
# outlined as bands clipped to the view (another sheet's reference is coloured, not outlined), and the bracket pair next to the
# caret is bold.
set -euo pipefail
echo "selection: xlsx formula colours (chromium)"
( cd tests/interaction && bun ./xlsx-formula-colors.mjs ) || {
  echo "selection: xlsx formula colours FAIL" >&2
  exit 1
}
