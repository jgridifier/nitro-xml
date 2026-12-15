#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# pptx Shape Format tab and multi-shape handles (#1285): Height / Width / Rotation boxes with units are one undo step over
# every selected shape, Lock Aspect Ratio is saved and scales the other side, a handle drag resizes or turns all the selected
# shapes by the same amount (live, Escape cancels), and pictures keep proportion on a corner drag until Shift.
set -euo pipefail
echo "selection: pptx shape format tab and multi-shape handles (chromium)"
( cd tests/interaction && bun ./pptx-shape-format.mjs ) || {
  echo "selection: pptx shape format tab and multi-shape handles FAIL" >&2
  exit 1
}
