#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# The Undo and Redo lists on the Excel and PowerPoint Quick Access Toolbar (#1262, #1285): the arrow lists the steps newest
# first in the app's words, a pick takes that step and every newer one as one operation, the Redo list holds them in order,
# Alt+Down / Down / Enter / Esc drive it from the keyboard, and an empty stack disables the arrow with the button.
set -euo pipefail
echo "selection: undo history lists (${SELECTION_BROWSERS:-chromium})"
( cd tests/interaction && bun ./undo-history.mjs ) || {
  echo "selection: undo history lists FAIL" >&2
  exit 1
}
