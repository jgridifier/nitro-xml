#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# Base chrome motion: a ribbon dropdown enters with the medium decelerate animation, never blocks input, and
# lasts at most 0.01 s under prefers-reduced-motion (xlsx demo, chromium).
set -euo pipefail
echo "selection: ribbon dropdown motion and reduced-motion override (chromium)"
( cd tests/interaction && bun ./ribbon-motion.mjs ) || {
  echo "selection: ribbon motion FAIL" >&2
  exit 1
}
