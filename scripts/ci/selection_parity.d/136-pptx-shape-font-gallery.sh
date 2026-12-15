#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# pptx Home > Shapes gallery and Font list (#1214): the Shapes grid by PowerPoint category (icons from the preset geometry,
# PowerPoint names, arrow keys, Enter inserts in one undo step, Recently Used Shapes) and the Font list (theme Headings and
# Body faces first, Recently Used Fonts, All Fonts, each entry in its own face, type to filter and complete, pick writes the face).
set -euo pipefail
echo "selection: pptx shape gallery and font list (chromium)"
( cd tests/interaction && bun ./pptx-shape-font-gallery.mjs ) || {
  echo "selection: pptx shape gallery and font list FAIL" >&2
  exit 1
}
