#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: docx tables (click in a cell, Tab / arrows, Table Layout ribbon, undo)"
( cd tests/interaction && bun ./docx-table.mjs ) || {
  echo "selection: docx table FAIL" >&2
  exit 1
}
