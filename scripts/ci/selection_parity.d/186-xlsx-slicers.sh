#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# Slicers by hand (#1466): on a table and a PivotTable, mouse and keyboard, settings, undo, delete, save and reopen.
set -euo pipefail
echo "selection: xlsx slicers (chromium)"
( cd tests/interaction && bun ./xlsx-slicers.mjs ) || {
  echo "selection: xlsx slicers FAIL" >&2
  exit 1
}
