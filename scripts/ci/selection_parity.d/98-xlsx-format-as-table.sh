#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx Format as Table: Ctrl+T dialog, banded rows and filter buttons, one-step undo and redo, style gallery, refusal, Convert to Range.
set -euo pipefail
echo "selection: xlsx format as table (chromium)"
( cd tests/interaction && bun ./xlsx-format-as-table.mjs ) || {
  echo "selection: xlsx format as table FAIL" >&2
  exit 1
}
