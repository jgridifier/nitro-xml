#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# PowerPoint context menus (#557): right-click / Shift+F10 / Menu key on a shape, the empty slide and a slide thumbnail
# open an Office-style role=menu; an unselected shape is selected first, a selected one keeps the selection; rows run the
# ribbon's commands (Cut, Copy, Paste, Duplicate, Delete, Bring to Front, Send to Back, Layout, New / Duplicate / Delete Slide).
set -euo pipefail
echo "selection: PowerPoint context menu (chromium)"
( cd tests/interaction && bun ./pptx-context-menu.mjs ) || {
  echo "selection: pptx context menu FAIL" >&2
  exit 1
}
