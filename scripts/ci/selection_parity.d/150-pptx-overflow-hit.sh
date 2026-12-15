#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# pptx text that overflows its text box is hit where it is drawn (#1270): a click on an overflowing line puts the caret in
# the box at that line, a triple click selects it and Tab indents it, a drag selects across it, a click where no text is
# drawn still hits the shape behind, and a shape in front of the overflow still wins.
set -euo pipefail
echo "selection: pptx overflow hit (chromium)"
( cd tests/interaction && bun ./pptx-overflow-hit.mjs ) || {
  echo "selection: pptx overflow hit FAIL" >&2
  exit 1
}
