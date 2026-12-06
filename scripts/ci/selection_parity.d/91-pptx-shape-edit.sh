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

echo "selection: PowerPoint chrome quick fixes (ribbon rows, layout shift, cursors, caret only while editing, shape drag sends no text actions, thumbnail ring) (chromium)"
( cd tests/interaction && bun ./pptx-chrome-quickwins.mjs ) || { echo "selection: pptx chrome quick fixes FAIL" >&2; exit 1; }

echo "selection: PowerPoint slide rail (live thumbnails, drag-reorder ghost and Esc, one Tab stop, context menu rows; release-build frame gate) (chromium)"
( cd tests/interaction && PPTX_RAIL_FRAME_GATE=1 bun ./pptx-rail-live.mjs ) || { echo "selection: pptx slide rail FAIL" >&2; exit 1; }
