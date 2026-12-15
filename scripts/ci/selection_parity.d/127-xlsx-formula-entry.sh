#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx formula entry (#1195): references in a formula being typed take Excel's colours (cell, formula bar and grid outlines),
# arrows point at cells in Enter mode and move the caret after F2, Enter closes the parentheses a formula left open, and Alt+=
# opens the SUM for editing with the proposed range pointed at.
set -euo pipefail
echo "selection: xlsx formula entry (chromium)"
( cd tests/interaction && bun ./xlsx-formula-entry.mjs ) || {
  echo "selection: xlsx formula entry FAIL" >&2
  exit 1
}
