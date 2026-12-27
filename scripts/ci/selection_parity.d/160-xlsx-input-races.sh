#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx input races (#1290): after a Name Box go-to, a click on the formula bar and typing act on the go-to target even while the
# engine's answer is slow, and the late answer neither ends nor moves that edit; keys pressed right after Enter act on the target too (#1482).
set -euo pipefail
echo "selection: xlsx input races (chromium)"
( cd tests/interaction && SELECTION_BROWSERS=chromium bun ./xlsx-input-races.mjs ) || {
  echo "selection: xlsx input races FAIL" >&2
  exit 1
}
