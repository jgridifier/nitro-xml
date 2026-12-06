#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# pptx Format Painter (#589): Home > Clipboard brush (click paints once, double-click until Esc), Ctrl+Shift+C / V,
# shape fill and first-run text format, a text selection carrying run formatting only, a refusal with nothing copied, and one undo
# step per paint.
set -euo pipefail
echo "selection: pptx Format Painter (chromium)"
( cd tests/interaction && bun ./pptx-format-painter.mjs ) || {
  echo "selection: pptx format painter FAIL" >&2
  exit 1
}
