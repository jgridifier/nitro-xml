#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx formula bar (#1204, #1196): the bar follows the active cell after undo, redo and Delete; a sheet switch updates the bar and
# the Name Box; Ctrl+S saves with focus on a sheet tab and writes the showing sheet as activeTab; the Number format box on Home
# names the active cell's format.
set -euo pipefail
echo "selection: xlsx formula bar (chromium, webkit, firefox)"
( cd tests/interaction && bun ./xlsx-formula-bar.mjs ) || {
  echo "selection: xlsx formula bar FAIL" >&2
  exit 1
}
