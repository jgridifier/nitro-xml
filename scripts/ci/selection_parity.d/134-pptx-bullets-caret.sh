#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# PowerPoint caret navigation after Bullets (#1235): the drawn list marker is zero width, so Home, End, Ctrl+Arrow,
# typing and Find land on the paragraph's text, not one or two characters off.
set -euo pipefail
echo "selection: PowerPoint caret navigation after Bullets (chromium)"
( cd tests/interaction && bun ./pptx-bullets-caret.mjs ) || {
  echo "selection: PowerPoint caret navigation after Bullets FAIL" >&2
  exit 1
}
