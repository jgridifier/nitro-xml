#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# PivotTables made and changed by hand (#624): fields by tick and drag, filters, folding, refresh, undo, save and reopen.
set -euo pipefail
echo "selection: xlsx pivot editing (chromium)"
( cd tests/interaction && bun ./xlsx-pivot-edit.mjs ) || {
  echo "selection: xlsx pivot editing FAIL" >&2
  exit 1
}
