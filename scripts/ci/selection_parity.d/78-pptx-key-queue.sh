#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: PowerPoint key queue folds piled-up characters and nudges without reordering (lane 10, #557) (chromium)"
( cd tests/interaction && bun ./pptx-key-queue.mjs ) || { echo "selection: PowerPoint key queue FAIL" >&2; exit 1; }
