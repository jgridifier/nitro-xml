#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: PowerPoint shape keys (Delete, Ctrl+X/C/V/D), Insert Text Box and Shape on the pptx-full demo (chromium)"
set +e
( cd tests/interaction && bun ./pptx-shape-edit.mjs )
rc=$?
set -e
if [ "$rc" -ne 0 ]; then
  echo "selection: pptx shape edit FAIL" >&2
  exit 1
fi
echo "selection: pptx rotated text box keeps rotation and autofit height; reopen matches (chromium)"
( cd tests/interaction && bun ./pptx-rotate-text.mjs ) || {
  echo "selection: pptx rotate text FAIL" >&2
  exit 1
}
echo "selection: pptx spAutoFit text box refits while typing; one undo; saved cy (chromium)"
( cd tests/interaction && bun ./pptx-autofit-edit.mjs ) || {
  echo "selection: pptx autofit edit FAIL" >&2
  exit 1
}

echo "selection: PowerPoint chrome quick fixes (ribbon rows, layout shift, cursors, caret only while editing, shape drag sends no text actions, thumbnail ring) (chromium)"
( cd tests/interaction && bun ./pptx-chrome-quickwins.mjs ) || { echo "selection: pptx chrome quick fixes FAIL" >&2; exit 1; }

echo "selection: PowerPoint selection and text-edit state model (click edits, Esc steps edit/select/none, multi-select, Insert Text Box caret, Ctrl+Z from the rail) (chromium)"
( cd tests/interaction && bun ./pptx-edit-model.mjs ) || { echo "selection: pptx edit model FAIL" >&2; exit 1; }

echo "selection: PowerPoint slide rail (live thumbnails, drag-reorder ghost and Esc, one Tab stop, context menu rows; release-build frame gate) (chromium)"
( cd tests/interaction && PPTX_RAIL_FRAME_GATE=1 bun ./pptx-rail-live.mjs ) || { echo "selection: pptx slide rail FAIL" >&2; exit 1; }

echo "selection: PowerPoint selection and text-edit state model (click edits, Esc steps edit/select/none, multi-select, Insert Text Box caret, Ctrl+Z from the rail) (chromium)"
( cd tests/interaction && bun ./pptx-edit-model.mjs ) || { echo "selection: pptx edit model FAIL" >&2; exit 1; }

echo "selection: PowerPoint empty-placeholder prompts (New Slide shows them, a click edits and hides one, typed text replaces it, none in the thumbnail, Slide Show or the saved file) (chromium)"
( cd tests/interaction && bun ./pptx-placeholder-prompts.mjs ) || { echo "selection: pptx placeholder prompts FAIL" >&2; exit 1; }
