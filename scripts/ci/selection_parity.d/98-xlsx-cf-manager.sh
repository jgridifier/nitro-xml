#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx Conditional Formatting Rules Manager: list, reorder, edit, re-range, delete, Cancel discards, undo, save and reopen.
set -euo pipefail
echo "selection: xlsx cf manager (chromium)"
( cd tests/interaction && bun ./xlsx-cf-manager.mjs ) || {
  echo "selection: xlsx cf manager FAIL" >&2
  exit 1
}
