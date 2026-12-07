#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# pptx canvas overlay look (#557, lane 8): round 8 px handles with a wide grab area, small-shape handle suppression,
# dashed outline in text edit, token colours in dark, inverted caret, one smart guide per axis, focus ring, unclipped rail ghost.
set -euo pipefail
echo "selection: pptx overlay style (chromium)"
( cd tests/interaction && bun ./pptx-overlay-style.mjs ) || {
  echo "selection: pptx overlay style FAIL" >&2
  exit 1
}
