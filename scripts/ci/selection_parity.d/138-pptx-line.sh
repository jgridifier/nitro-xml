#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# pptx lines (#1246): a Line paints as a thin stroke (never a filled box), is hit on its stroke and not in the empty
# part of its frame, shows two end handles, moves an end by drag (Shift: 45 degree steps) in one undo step, and is
# inserted from the press point to the release point.
set -euo pipefail
echo "selection: pptx line (chromium)"
( cd tests/interaction && bun ./pptx-line.mjs ) || {
  echo "selection: pptx line FAIL" >&2
  exit 1
}
