#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# pptx Find polish (#1214, #1254): the header search box and Ctrl+F (also from the notes pane) open the one Find dialog,
# the match is selected and highlighted on its slide, Find searches the speaker notes, "Unsaved changes" flips on the
# first edit, Slide Show ends on a black end screen, and getSelection() after typing answers with the live offsets.
set -euo pipefail
echo "selection: pptx find polish (chromium)"
( cd tests/interaction && bun ./pptx-find-polish.mjs ) || {
  echo "selection: pptx find polish FAIL" >&2
  exit 1
}
