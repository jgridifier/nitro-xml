#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# PowerPoint text formatting that acts where the user expects (#1241): Bullets, Numbering and Line Spacing act on the
# paragraphs the caret or selection touches, and a character format with only a caret formats the word under it or the
# next typed text.
set -euo pipefail
echo "selection: PowerPoint paragraph and caret formatting (chromium)"
( cd tests/interaction && bun ./pptx-paragraph-format.mjs ) || {
  echo "selection: PowerPoint paragraph and caret formatting FAIL" >&2
  exit 1
}
