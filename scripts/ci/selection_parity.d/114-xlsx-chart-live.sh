#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx charts follow their cells (#1110): typing a new value into a cell a chart reads redraws the chart, and Undo
# brings the old chart back.
set -euo pipefail
echo "selection: xlsx chart live values (chromium)"
( cd tests/interaction && bun ./xlsx-chart-live.mjs ) || {
  echo "selection: xlsx chart live values FAIL" >&2
  exit 1
}
