#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# pptx shortcuts and typing undo (#527, #727): Ctrl+D / Ctrl+M, End collapses a word selection before typing,
# one Ctrl+Z undoes the whole typing run or paste without removing the original title text.
set -euo pipefail
echo "selection: pptx shortcuts + typing undo (chromium)"
( cd tests/interaction && bun ./pptx-shortcuts-undo.mjs ) || {
  echo "selection: pptx shortcuts + typing undo FAIL" >&2
  exit 1
}
