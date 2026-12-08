#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: pptx Home font name and size boxes (pick from the lists, type a size, refusal, Escape, keyboard) (chromium)"
( cd tests/interaction && bun ./pptx-font-boxes.mjs ) || { echo "selection: pptx font boxes FAIL" >&2; exit 1; }
