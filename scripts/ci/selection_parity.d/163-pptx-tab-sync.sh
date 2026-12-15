#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# pptx contextual tabs follow the settled selection (#1295): looped 30 times, a caret in a table cell, a click on the empty
# slide and a click on the table's edge, and after each step the Table Layout tab shows exactly while a table is selected.
set -euo pipefail
echo "selection: pptx tab sync (chromium)"
( cd tests/interaction && bun ./pptx-tab-sync.mjs ) || {
  echo "selection: pptx tab sync FAIL" >&2
  exit 1
}
