#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx chart editing (#606): the right-click menu of a chart changes its type, source range and title, a refused range
# is reported with its code, a row inserted inside the source range expands the series, and undo puts every change back.
set -euo pipefail
echo "selection: xlsx chart edit (chromium)"
( cd tests/interaction && bun ./xlsx-chart-edit.mjs ) || {
  echo "selection: xlsx chart edit FAIL" >&2
  exit 1
}
