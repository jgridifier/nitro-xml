#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# pptx multi-selection styling and keys (#1285): Fill, Outline, Font Color, Bold and Font Size over three selected shapes
# are one undo step each; Align / Distribute are checked by geometry; Shift+Arrow resizes, Alt+Left / Right rotate, and the
# Arrange > Rotate / Flip items turn and mirror every selected shape; the caret keys still work while text is edited; shape
# commands are disabled and refused with nothing selected.
set -euo pipefail
echo "selection: pptx multi-selection styling and keys (chromium)"
( cd tests/interaction && bun ./pptx-multi-style.mjs ) || {
  echo "selection: pptx multi-selection styling and keys FAIL" >&2
  exit 1
}
