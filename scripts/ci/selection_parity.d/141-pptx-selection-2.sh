#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# PowerPoint selection (#1214): a triple-click selects the paragraph under the pointer, Tab and Shift+Tab with no text edit cycle
# the slide's shapes in z-order and wrap, Tab in text edit still indents, the slide rail multi-selects (Ctrl+click, Shift+click,
# Shift+Down) with Delete and Duplicate acting on the set as one undo step, and a drag of several slides shows the insertion line
# and lands in the right place with one undo.
set -euo pipefail
echo "selection: PowerPoint selection, Tab cycling and rail multi-select (chromium)"
( cd tests/interaction && bun ./pptx-selection-2.mjs ) || {
  echo "selection: PowerPoint selection, Tab cycling and rail multi-select FAIL" >&2
  exit 1
}
