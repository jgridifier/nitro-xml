#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx cut and paste is a move (#1190): real Ctrl+X / Ctrl+V on the issue's two scenarios (A3:B3 to G5, A1 to D9),
# the formulas that read the moved cells following them, and one undo step.
set -euo pipefail
echo "selection: xlsx cut-paste moves cells and the formulas that read them (chromium)"
( cd tests/interaction && bun ./xlsx-cut-move.mjs ) || {
  echo "selection: xlsx cut move FAIL" >&2
  exit 1
}
