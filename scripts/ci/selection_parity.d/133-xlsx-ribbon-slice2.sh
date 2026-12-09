#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx Home ribbon slice 2 (#1189): the Font and Font Size boxes (pick, type, refusal with a message, follow the selection),
# the split Paste button (Paste, Values, Formulas, Transpose) and the Fill menu (Down, Right, Up, Left, one undo step each).
set -euo pipefail
echo "selection: xlsx ribbon slice 2 (chromium)"
( cd tests/interaction && bun ./xlsx-ribbon-slice2.mjs ) || {
  echo "selection: xlsx ribbon slice 2 FAIL" >&2
  exit 1
}
