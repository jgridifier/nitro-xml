#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# The Home tab fits a 1280 px window (#1313, part of #1285): PowerPoint Home shows Clipboard, Slides, Font, Paragraph, Drawing
# and Editing unfolded, Excel Home shows every group unfolded, every control has a box inside the ribbon, narrower windows step
# groups down in Office's order (large buttons to small, labels off, then chips from the right), and the compact two-row Font
# group still runs (Bold, the size box, arrow keys in drawn order).
set -euo pipefail
echo "selection: Home tab fit at 1280 (${SELECTION_BROWSERS:-chromium})"
( cd tests/interaction && bun ./pptx-home-fit.mjs ) || {
  echo "selection: Home tab fit FAIL" >&2
  exit 1
}
