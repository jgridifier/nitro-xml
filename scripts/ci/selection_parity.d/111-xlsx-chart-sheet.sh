#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx chart sheets (#889): the sheet's chart fills the view with no grid or headers, its tab stays, and typing on it
# edits nothing.
set -euo pipefail
echo "selection: xlsx chart sheet (chromium)"
( cd tests/interaction && bun ./xlsx-chart-sheet.mjs ) || {
  echo "selection: xlsx chart sheet FAIL" >&2
  exit 1
}
