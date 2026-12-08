#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx Borders split button (#911): Thick Outside, then Line Color and All Borders over B2:D4, painted edges (and the
# cells across the perimeter), one undo step, and the borders surviving a save and reopen.
set -euo pipefail
echo "selection: xlsx Borders (chromium)"
( cd tests/interaction && bun ./xlsx-borders.mjs ) || {
  echo "selection: xlsx borders FAIL" >&2
  exit 1
}
