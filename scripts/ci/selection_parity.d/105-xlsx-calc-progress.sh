#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx: a commit made while the calculation engine is still being built paints at once, the status bar shows
# "Calculating (n%)" and clears it, and the dependent values land when the build is done (#606).
set -euo pipefail
echo "selection: xlsx calc progress (chromium)"
( cd tests/interaction && bun ./xlsx-calc-progress.mjs ) || {
  echo "selection: xlsx calc progress FAIL" >&2
  exit 1
}
