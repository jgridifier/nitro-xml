#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# PowerPoint polish (#1214): no red frame after the font-size box, the Line Spacing menu with its check and one undo step,
# the shape, text and thumbnail context menus, and the Slide Show end screen.
set -euo pipefail
echo "selection: pptx polish (chromium, webkit, firefox)"
( cd tests/interaction && bun ./pptx-polish.mjs ) || {
  echo "selection: pptx polish FAIL" >&2
  exit 1
}
