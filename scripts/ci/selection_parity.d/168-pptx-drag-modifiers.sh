#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# pptx drag modifiers (#1285, lane 4): Ctrl+drag copies one shape or a selection (one undo step, copies selected, Escape
# cancels, Ctrl released mid-drag is a plain move), Ctrl+handle resizes from the centre (Shift+Ctrl keeps proportion), a
# resize edge snaps to a neighbour's edge with a guide (Alt turns it off), Shift+rotate snaps to 15 degrees (chromium).
set -euo pipefail
echo "selection: pptx drag modifiers, copy, centre resize, resize snap, rotate snap (chromium)"
( cd tests/interaction && bun ./pptx-drag-modifiers.mjs ) || {
  echo "selection: pptx drag modifiers FAIL" >&2
  exit 1
}
