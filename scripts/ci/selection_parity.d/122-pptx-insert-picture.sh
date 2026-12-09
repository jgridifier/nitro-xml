#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# pptx Insert > Picture (file picker), pasted image, dropped image file; typing on a table edits a cell cleanly.
set -euo pipefail
echo "selection: pptx insert picture (picker, paste, drop, undo) and typing on a table (chromium)"
( cd tests/interaction && bun ./pptx-insert-picture.mjs ) || { echo "selection: pptx insert picture FAIL" >&2; exit 1; }
