#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# pptx arrows (#1267): the Shapes gallery's Lines row lists Line, Arrow, Double Arrow; an Arrow and a Double Arrow are
# inserted by press-drag-release (Shift snaps to 45 degrees) with a:headEnd / a:tailEnd saved and painted at the right
# ends; Shape Outline > Arrows changes a head in one undo step; the saved heads reopen.
set -euo pipefail
echo "selection: pptx arrows (chromium)"
( cd tests/interaction && bun ./pptx-arrows.mjs ) || {
  echo "selection: pptx arrows FAIL" >&2
  exit 1
}
