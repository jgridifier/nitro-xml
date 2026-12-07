#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# Per-frame cost of arrow-key navigation on the Excel full and embedded demos (chromium): 20 arrow presses,
# each waiting for the Name Box; fewer than 1,500 DOM mutation records per arrow (hard). Key-to-paint and long
# tasks are printed, and a long task over the 200 ms spec limit fails only with FRAME_COST_STRICT=1.
set -euo pipefail
echo "selection: xlsx per-frame cost, arrow keys on the full and embedded demos (chromium)"
( cd tests/interaction && bun ./frame-cost.mjs ) || {
  echo "selection: xlsx frame cost FAIL" >&2
  exit 1
}
