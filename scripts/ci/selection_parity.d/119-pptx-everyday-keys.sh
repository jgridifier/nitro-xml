#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# PowerPoint everyday keys and wheel (#1205, #1206, #1207): Tab and Alt+Shift+arrows change the list level, font size and
# alignment keys, undo from the rail, rail Ctrl+Up/Down and Enter, wheel changes slide when the slide fits, Fit scales
# a small deck up, and Move Slide keeps the rail in step.
set -euo pipefail
echo "selection: PowerPoint everyday keys, wheel and rail order (chromium)"
( cd tests/interaction && bun ./pptx-everyday-keys.mjs ) || {
  echo "selection: PowerPoint everyday keys, wheel and rail order FAIL" >&2
  exit 1
}
