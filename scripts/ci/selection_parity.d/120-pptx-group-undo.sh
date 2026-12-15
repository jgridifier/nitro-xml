#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# pptx Group keeps each member on top (#1208): the group sits at the front-most member's slot, Ungroup puts the members
# back at the group's slot in order; and a drag or arrow nudge over several selected shapes is one undo step (#1209).
set -euo pipefail
echo "selection: pptx group z-order and multi-shape undo (chromium)"
( cd tests/interaction && bun ./pptx-group-undo.mjs ) || {
  echo "selection: pptx group undo FAIL" >&2
  exit 1
}
