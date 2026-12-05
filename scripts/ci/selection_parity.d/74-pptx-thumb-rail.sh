#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: PowerPoint thumbnail rail follows New Slide, Duplicate, Delete, undo and redo (#516) (chromium)"
( cd tests/interaction && bun ./pptx-thumb-rail.mjs ) || { echo "selection: PowerPoint thumbnail rail follows New Slide, Duplicate, Delete, undo and redo (#516) FAIL" >&2; exit 1; }
